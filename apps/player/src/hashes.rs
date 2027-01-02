//! The state after each tick, for comparing two builds.

use crate::{
    Result,
    orbit::Orbit,
    player::Player,
    scene::Pile,
    show::{Controls, Show},
};
#[cfg(not(target_arch = "wasm32"))]
use std::time::{Duration, Instant};

/// Of a pile with this many bodies. Somebody throws a ball at it once a second.
pub fn pile(bodies: u16, ticks: u64) -> Result<Vec<u64>> {
    let played = run(Pile { bodies }, Orbit::new(bodies), ticks, |tick| {
        (tick % 60 == 30).then(|| vec![("Key.B", true)])
    });
    Ok(played?.0)
}

/// Of a game that `controls` plays, with the keys of `presses`, in the order of their ticks.
pub fn pressed<S: Show>(
    show: S,
    controls: impl Controls<S::Game>,
    presses: &[crate::script::Press],
    ticks: u64,
) -> Result<Vec<u64>> {
    let played = run(show, controls, ticks, |tick| {
        let from = presses.partition_point(|press| press.tick < tick);
        let now = presses[from..]
            .iter()
            .take_while(|press| press.tick == tick);
        Some(now.map(|press| (press.key.as_str(), press.down)).collect())
    });
    Ok(played?.0)
}

/// How often a shared run without a window looks at what came, several times a tick.
#[cfg(not(target_arch = "wasm32"))]
const LOOK: Duration = Duration::from_millis(4);
/// How long it still sends once it has its ticks, so that the others get the inputs they lack.
#[cfg(not(target_arch = "wasm32"))]
const LINGER: Duration = Duration::from_secs(1);
/// How long it waits for the others before it gives up. Nobody is there to close it.
#[cfg(not(target_arch = "wasm32"))]
const PATIENCE: Duration = Duration::from_secs(60);

/// The hash of each of the first `ticks` ticks of a run that `player` shares with others, once the
/// inputs for them all came, and the replay of the run. In real time, as the others play, with the
/// keys of `presses`, as [`pressed`]. Says on standard error whom it waits for.
///
/// # Errors
/// If the run stops, also in the time that it still sends: the others may have found only then
/// that their hashes of the last ticks differ.
#[cfg(not(target_arch = "wasm32"))]
pub fn shared<S: Show>(
    player: Player<S>,
    controls: impl Controls<S::Game>,
    presses: &[crate::script::Press],
    ticks: u64,
) -> Result<(Vec<u64>, Vec<u8>)> {
    let mut run = Shared::new(player, controls, presses, ticks)?;
    let mut last = Instant::now();
    loop {
        let now = Instant::now();
        if run.frame(now.saturating_duration_since(last))? {
            return Ok((run.hashes, run.player.replay()?));
        }
        last = now;
        std::thread::sleep(LOOK);
    }
}

/// A shared run without a window. It has no clock of its own.
#[cfg(not(target_arch = "wasm32"))]
struct Shared<'a, S: Show, C> {
    player: Player<S>,
    controls: C,
    /// Those that aren't pressed yet.
    presses: &'a [crate::script::Press],
    seated: Option<(u32, String)>,
    /// Whom it said that it waits for.
    said: Option<String>,
    hashes: Vec<u64>,
    /// How many hashes it wants.
    most: usize,
    /// The time since the last hash that it wanted came.
    since: Duration,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a, S: Show, C: Controls<S::Game>> Shared<'a, S, C> {
    fn new(
        player: Player<S>,
        controls: C,
        presses: &'a [crate::script::Press],
        ticks: u64,
    ) -> Result<Self> {
        Ok(Self {
            player,
            controls,
            presses,
            seated: None,
            said: None,
            hashes: vec![],
            most: usize::try_from(ticks)?,
            since: Duration::ZERO,
        })
    }

    /// The run goes on for this much time. Whether it is done.
    fn frame(&mut self, elapsed: Duration) -> Result<bool> {
        // The keys send for the seat, so it comes before the first of them.
        crate::window::seat(&self.player, &mut self.controls, &mut self.seated);
        let (presses, controls) = (&mut self.presses, &mut self.controls);
        self.player.share(elapsed, &mut |tick| {
            let now = presses.partition_point(|press| press.tick <= tick);
            let (now, later) = presses.split_at(now);
            *presses = later;
            let inputs = now.iter().map(|press| controls.key(&press.key, press.down));
            inputs.flatten().collect()
        })?;
        self.look(elapsed)
    }

    /// Takes the hashes that came in this frame.
    fn look(&mut self, elapsed: Duration) -> Result<bool> {
        let Some(peers) = self.player.peers() else {
            return Err("nobody shares this run".into());
        };
        // First: hashes of a run that went wrong are no result, even if all came.
        if let Some(why) = peers.over() {
            return Err(why.into());
        }
        self.since += elapsed;
        if self.hashes.len() < self.most && !peers.news().is_empty() {
            self.hashes.extend_from_slice(peers.news());
            self.hashes.truncate(self.most);
            self.since = Duration::ZERO;
        }
        if self.hashes.len() == self.most {
            return Ok(self.since >= LINGER);
        }
        let waits_for = peers.waits_for();
        if waits_for != self.said {
            if let Some(whom) = &waits_for {
                eprintln!("waiting for {whom}");
            }
            self.said = waits_for;
        }
        if self.since >= PATIENCE {
            let whom = self.said.as_deref().unwrap_or("the others");
            return Err(format!("waited a minute for {whom}").into());
        }
        Ok(false)
    }
}

/// The first line of a file of the hashes that a client restored from a server. `kepler replay
/// check --hashes` reads the lines after it: a tick and the state hash of its snapshot, in hex.
pub const RESTORED: &str = "# kepler-player: the state hash of each tick restored from the server";

/// Where the hashes of a client go if nobody says so.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const DEFAULT_RESTORED: &str = "restored.hashes";

/// The hashes that a client restored, as a file for `kepler replay check --hashes`.
#[must_use]
pub fn restored(ticks: &[(u64, u64)]) -> String {
    let mut text = format!("{RESTORED}\n");
    for (tick, hash) in ticks {
        text.push_str(&format!("{tick} {hash:016x}\n"));
    }
    text
}

/// `keys` says which keys go down or up before a tick.
pub fn run<'k, S: Show>(
    show: S,
    mut controls: impl Controls<S::Game>,
    ticks: u64,
    keys: impl Fn(u64) -> Option<Vec<(&'k str, bool)>>,
) -> Result<(Vec<u64>, Player<S>)> {
    let mut player = Player::new(show);
    let hashes = (0..ticks)
        .map(|tick| {
            for (key, down) in keys(tick).unwrap_or_default() {
                player.input(controls.key(key, down));
            }
            player.step()?;
            player.hash()
        })
        .collect::<Result<_>>()?;
    Ok((hashes, player))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        peers::tests::{Net, TICK, neutral_hello},
        script::Press,
    };
    use kepler_netsim::{Channel, Impairments};

    /// Keys that go down and up again within one slow frame count, and at the same ticks as with
    /// quick frames: the replay of the run has the same inputs, and each tick the same hash.
    #[test]
    fn a_script_presses_at_the_same_ticks_at_any_frame_rate() {
        let press = |tick, down| Press {
            tick,
            key: "Key.K".into(),
            down,
        };
        let presses = [(0, true), (3, false), (11, true), (12, false), (26, true)];
        let presses = presses.map(|(tick, down)| press(tick, down));
        // Some frames take as long as four ticks, and some less than one.
        let run = |frames: &[u64]| {
            let mut net = Net::new(Impairments::NONE);
            let (a, drive) = net.player(0, 1);
            let mut run = Shared::new(a, drive, &presses, 40).unwrap();
            for micros in frames.iter().cycle() {
                net.tick();
                if run.frame(Duration::from_micros(*micros)).unwrap() {
                    break;
                }
            }
            let replay = run.player.replay().unwrap();
            let replay = kepler_replay::Replay::<kepler_runtime::Input>::from_bytes(&replay);
            let inputs = replay.unwrap().inputs.into_iter();
            let inputs = inputs.filter(|timed| timed.tick < 40).map(|timed| {
                let input = serde_json::to_string(&timed.input).unwrap();
                (timed.tick, input)
            });
            (run.hashes, inputs.collect::<Vec<_>>())
        };
        let (hashes, inputs) = run(&[TICK]);
        // The key acts two ticks after each press: the delay of the inputs.
        let pushes = inputs
            .iter()
            .filter(|(_, input)| input.contains(r#""Push":1"#));
        let pushes: Vec<u64> = pushes.map(|(tick, _)| *tick).collect();
        let want = (2..5).chain(13..14).chain(28..40);
        assert_eq!(pushes, want.collect::<Vec<_>>());
        for frames in [&[4 * TICK][..], &[5_000], &[70_000, 1_000, 40_000]] {
            assert_eq!(run(frames), (hashes.clone(), inputs.clone()), "{frames:?}");
        }
    }

    /// A peer that plays by hand gives the same inputs, and then another hash for the last tick
    /// that is asked for: in the frame that confirms that tick, or only once all hashes are in.
    /// Without it, the run ends well.
    #[test]
    fn a_desync_at_the_last_ticks_is_no_success() {
        const TICKS: u64 = 31;
        let run = |wrong_at: Option<u64>| {
            let mut net = Net::new(Impairments::NONE);
            let (a, drive) = net.player(0, 2);
            net.tick();
            let mut b = net.rogue(1);
            let hello = serde_json::to_vec(&neutral_hello()).unwrap();
            b.send_to(0, Channel::Ordered, hello).unwrap();
            let mut run = Shared::new(a, drive, &[], TICKS).unwrap();
            for frame in 0..200_u64 {
                net.tick();
                let had = run.hashes.len();
                let hashes = match wrong_at {
                    Some(at) if frame >= at => "[[30,1]]",
                    _ => "[]",
                };
                let packet = format!(
                    r#"{{"from":1,"ack":{frame},"first":{},"pads":[{{}}],"hashes":{hashes}}}"#,
                    frame + 2
                );
                let packet = packet.into_bytes();
                b.send_to(0, Channel::Datagram, packet).unwrap();
                match run.frame(Duration::from_micros(TICK)) {
                    Ok(true) => return (had, Ok(frame)),
                    Ok(false) => {}
                    Err(e) => return (had, Err(e.to_string())),
                }
            }
            panic!("it never ends");
        };
        let most = usize::try_from(TICKS).unwrap();
        let (had, done) = run(None);
        let done = done.unwrap();
        assert_eq!(had, most);
        let want = "out of step with player 1 at tick 30: the state hash is ";
        // From the start, so that it shows in the frame that confirms tick 30.
        let (had, said) = run(Some(0));
        assert!(had < most, "{had}");
        assert!(said.as_ref().unwrap_err().starts_with(want), "{said:?}");
        // Ten frames before the end, and in the last one.
        for at in [done - 10, done - 1] {
            let (had, said) = run(Some(at));
            assert_eq!(had, most);
            assert!(said.as_ref().unwrap_err().starts_with(want), "{said:?}");
        }
    }

    #[test]
    fn restored_hashes_are_one_line_a_tick() {
        assert_eq!(restored(&[]), format!("{RESTORED}\n"));
        let text = restored(&[(3, 0xab), (5, u64::MAX)]);
        assert_eq!(
            text,
            format!("{RESTORED}\n3 00000000000000ab\n5 ffffffffffffffff\n")
        );
    }

    #[test]
    fn somebody_plays() {
        let pile = pile(5, 40).unwrap();
        let mut alone = Player::new(Pile { bodies: 5 });
        for (tick, hash) in pile.into_iter().enumerate() {
            alone.step().unwrap();
            // Tick 30 is the first with a ball.
            assert_eq!(hash == alone.hash().unwrap(), tick < 30, "{tick}");
        }
    }

    /// The presses of a script change the state from their tick on. Z binds nothing, and the press of
    /// K at the same tick counts all the same.
    #[test]
    fn a_project_plays_the_keys_of_its_script() {
        let (show, drive) = crate::drive::neutral();
        let still = pressed(show, drive, &[], 20).unwrap();
        assert_eq!(still.len(), 20);
        let press = |tick, key: &str, down| Press {
            tick,
            key: key.into(),
            down,
        };
        let presses = [
            press(10, "Key.K", true),
            press(10, "Key.Z", true),
            press(14, "Key.K", false),
        ];
        let (show, drive) = crate::drive::neutral();
        let pushed = pressed(show, drive, &presses, 20).unwrap();
        for (tick, (a, b)) in still.iter().zip(&pushed).enumerate() {
            assert_eq!(a == b, tick < 10, "{tick}");
        }
    }
}
