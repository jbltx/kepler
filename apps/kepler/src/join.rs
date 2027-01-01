//! `kepler play <project> --join <url> --cert-hash <hash>`: a player of `kepler serve-game` that an
//! agent drives, through lines of JSON on stdin and stdout. It sends the same messages as a person's
//! player: its inputs are ordinary inputs on the wire, so they go into the server's journal, and
//! the replay of the run needs no agent.
//!
//! Each line on stdin is a request, and each gets one line on stdout:
//!
//! - `{"type": "sense"}` gives what the agent's seat sees, from the newest snapshot.
//! - `{"type": "act", "action": …}` sends an action for a tick soon, and gives that tick.

use std::{
    collections::VecDeque,
    io::{self, BufRead},
    path::PathBuf,
    sync::mpsc,
    thread,
    time::Duration,
};

use kepler_wire::{MAX_INPUT, Message};
use serde::Deserialize;
use serde_json::Value;

use crate::play::{Failure, wrong};

mod project;

/// How long the player waits for the server at most before it looks at its requests again.
const LOOK: Duration = Duration::from_millis(5);
/// Ticks that an action goes ahead on top of the way to the server.
const MARGIN: u64 = 2;

#[derive(Debug, PartialEq)]
pub struct Options {
    pub url: String,
    pub hash: [u8; 32],
    /// Where the tick and state hash of each snapshot go when it ends.
    pub hashes: Option<PathBuf>,
    /// The project folder: the run is of that project, through the runtime.
    pub project: PathBuf,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Request {
    Sense,
    Act { action: Value },
}

/// The SHA-256 of a certificate, as `kepler serve-game` prints it: 64 hex digits.
pub fn parse_hash(text: &str) -> Result<[u8; 32], Failure> {
    let why = || wrong("--cert-hash takes the 64 hex digits that `kepler serve-game` prints");
    if text.len() != 64 || !text.is_ascii() {
        return Err(why());
    }
    let mut hash = [0; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).map_err(|_| why())?;
    }
    Ok(hash)
}

pub fn run(options: &Options) -> Result<u8, Failure> {
    project::run(options, &options.project)
}

/// Whether the actions are done: the server acknowledged each, and the newest snapshot comes after
/// the tick of the last, `last_tick`, which is 0 before the first.
fn settled(pending: usize, newest: Option<u64>, last_tick: u64) -> bool {
    pending == 0 && (last_tick == 0 || newest.is_some_and(|tick| tick > last_tick))
}

/// How many ticks ahead of the server's an action goes: the way there, half the round trip, and a
/// tick and [`MARGIN`] on top. It reaches the server those few ticks early, whatever the lag:
/// the server takes an input at most `Config::early` ticks early.
fn lead(round_trip: u64, tick_micros: u32) -> u64 {
    (round_trip / 2).div_ceil(u64::from(tick_micros.max(1))) + 1 + MARGIN
}

/// Whether an input of `bytes` goes in the same datagram as the inputs that wait, `unacked`.
/// [`Client::send`] sends only the oldest that fit one datagram until the server has them, so a
/// later one would leave a round trip later, and come too late for its tick.
///
/// An input longer than [`MAX_INPUT`] is an error: the server never takes it, and encoding it
/// with the others would panic.
fn fits(
    unacked: &VecDeque<kepler_wire::Input>,
    bytes: &[u8],
    max_datagram: usize,
) -> Result<bool, String> {
    if bytes.len() > MAX_INPUT {
        return Err(kepler_wire::Error::InputTooLong { len: bytes.len() }.to_string());
    }
    if unacked.is_empty() {
        return Ok(true);
    }
    let mut inputs: Vec<kepler_wire::Input> = unacked.iter().cloned().collect();
    inputs.push(kepler_wire::Input {
        tick: u64::MAX,
        bytes: bytes.to_vec(),
    });
    Ok(Message::Inputs { first: 0, inputs }.encode().len() <= max_datagram)
}

/// Whether a snapshot of `tick` is newer than the newest one that the player loaded. A batch of
/// datagrams may bring them out of order, and the client filters only against the ones it kept.
fn newer(tick: u64, loaded: &[(u64, u64)]) -> bool {
    loaded.last().is_none_or(|(newest, _)| tick > *newest)
}

/// The lines of stdin, on a thread of their own. The channel closes at the end of stdin.
fn read_lines() -> mpsc::Receiver<String> {
    let (to, from) = mpsc::channel();
    thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { return };
            if !line.trim().is_empty() && to.send(line).is_err() {
                return;
            }
        }
    });
    from
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cert_hash_has_64_hex_digits() {
        let hash = parse_hash(&"ab".repeat(32)).unwrap();
        assert_eq!(hash, [0xab; 32]);
        assert!(parse_hash("ab12").is_err());
        assert!(parse_hash(&"zz".repeat(32)).is_err());
    }

    #[test]
    fn an_action_reaches_the_server_within_its_early_window() {
        // 60 ticks a second and 3 s each way, as `serve-game --lag 3000`: 180 ticks there. The
        // whole round trip on top of the tick now would reach the server 180 ticks early.
        let lead = lead(6_000_000, 16_667);
        assert_eq!(lead, 180 + 1 + MARGIN);
        assert!(lead - 180 <= kepler_server::Config::DEFAULT.early);
        assert_eq!(super::lead(0, 16_667), 1 + MARGIN);
    }

    #[test]
    fn an_action_waits_until_it_fits_the_datagram_on_its_way() {
        let input = |n: usize| kepler_wire::Input {
            tick: 10,
            bytes: vec![b'x'; n],
        };
        let mut unacked = VecDeque::new();
        assert_eq!(fits(&unacked, &[0; 450], 1200), Ok(true), "nothing waits");
        unacked.push_back(input(450));
        assert_eq!(fits(&unacked, &[0; 450], 1200), Ok(true));
        unacked.push_back(input(450));
        assert_eq!(
            fits(&unacked, &[0; 450], 1200),
            Ok(false),
            "a third goes a round trip later"
        );
        assert_eq!(fits(&unacked, &[0; 100], 1200), Ok(true));
    }

    #[test]
    fn an_action_too_long_is_an_error_also_behind_one_that_waits() {
        let mut unacked = VecDeque::new();
        let long = vec![b'x'; MAX_INPUT + 1];
        assert!(fits(&unacked, &long, 1200).is_err(), "nothing waits");
        unacked.push_back(kepler_wire::Input {
            tick: 10,
            bytes: vec![b'x'; 20],
        });
        // Encoding it with the one that waits would panic.
        let error = fits(&unacked, &long, 1200).unwrap_err();
        assert!(error.contains(&format!("{}", MAX_INPUT + 1)), "{error}");
        assert_eq!(fits(&unacked, &[b'x'; MAX_INPUT], 1200), Ok(true));
    }

    #[test]
    fn an_older_snapshot_in_the_same_batch_is_skipped() {
        assert!(newer(101, &[]));
        assert!(newer(102, &[(101, 0)]));
        assert!(!newer(101, &[(102, 0)]), "102 came first in the batch");
        assert!(!newer(102, &[(102, 0)]));
    }

    #[test]
    fn it_leaves_once_its_actions_ran() {
        assert!(settled(0, None, 0), "it sent nothing");
        assert!(!settled(1, Some(20), 10), "the server doesn't have one yet");
        assert!(!settled(0, Some(10), 10), "tick 10 hasn't run");
        assert!(!settled(0, None, 10));
        assert!(settled(0, Some(11), 10));
    }
}
