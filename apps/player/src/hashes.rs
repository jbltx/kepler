//! The state after each tick, for comparing two builds.

use crate::{
    Result,
    orbit::Orbit,
    player::Player,
    scene::Pile,
    show::{Controls, Show},
};

/// Of a pile with this many bodies. Somebody throws a ball at it once a second.
pub fn pile(bodies: u16, ticks: u64) -> Result<Vec<u64>> {
    let played = run(Pile { bodies }, Orbit::new(bodies), ticks, |tick| {
        (tick % 60 == 30).then(|| vec![("Key.B", true)])
    });
    Ok(played?.0)
}

/// Of a game that `controls` plays, with the keys of `presses`, in the order of their ticks.
#[cfg(not(target_arch = "wasm32"))]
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

/// The web page plays the sample until it loads a project (#948).
#[cfg(target_arch = "wasm32")]
pub use crate::arena::{check, replay};

/// Of the sample, or of a pile with this many bodies, as the web page asks until it loads a
/// project (#948).
#[cfg(target_arch = "wasm32")]
pub fn hashes(bodies: Option<u16>, ticks: u64) -> Result<Vec<u64>> {
    match bodies {
        Some(bodies) => pile(bodies, ticks),
        None => crate::arena::hashes(ticks),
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
