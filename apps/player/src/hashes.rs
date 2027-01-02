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
/// inputs for them all came, and the replay of the run. In real time, as the others play. With the keys of `presses`, as [`pressed`]. Says on
/// standard error whom it waits for.
#[cfg(not(target_arch = "wasm32"))]
pub fn shared<S: Show>(
    mut player: Player<S>,
    mut controls: impl Controls<S::Game>,
    presses: &[crate::script::Press],
    ticks: u64,
) -> Result<(Vec<u64>, Vec<u8>)> {
    let most = usize::try_from(ticks)?;
    let mut hashes = vec![];
    let mut presses = presses.iter().peekable();
    let (mut seated, mut said) = (None, None);
    let mut came = Instant::now();
    loop {
        player.frame(Instant::now())?;
        crate::window::seat(&player, &mut controls, &mut seated);
        while let Some(press) = presses.next_if(|press| press.tick <= player.ticks()) {
            player.input(controls.key(&press.key, press.down));
        }
        let Some(peers) = player.peers() else {
            return Err("nobody shares this run".into());
        };
        if hashes.len() < most && !peers.news().is_empty() {
            hashes.extend_from_slice(peers.news());
            hashes.truncate(most);
            came = Instant::now();
        }
        if hashes.len() == most {
            if came.elapsed() >= LINGER {
                return Ok((hashes, player.replay()?));
            }
        } else if let Some(why) = peers.over() {
            return Err(why.into());
        } else {
            let waits_for = peers.waits_for();
            if waits_for != said {
                if let Some(whom) = &waits_for {
                    eprintln!("waiting for {whom}");
                }
                said = waits_for;
            }
            if came.elapsed() >= PATIENCE {
                let whom = said.unwrap_or_else(|| "the others".into());
                return Err(format!("waited a minute for {whom}").into());
            }
        }
        std::thread::sleep(LOOK);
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
    use crate::script::Press;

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
