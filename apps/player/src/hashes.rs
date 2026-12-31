//! The state after each tick, for comparing two builds.

use crate::{
    Result,
    arena::ArenaShow,
    follow::Follow,
    orbit::Orbit,
    player::Player,
    scene::Pile,
    show::{Controls, Show},
};
use kepler_arena::{DOCUMENTS, Setup};
use std::sync::Arc;

/// Keys of arena, with the tick that each goes down or up before. The hero casts at a goblin, tries
/// again too early, walks into the lava, burns, walks out to the side, and casts again.
pub const ARENA: [(u64, &str, bool); 12] = [
    (10, "Mouse.LeftButton", true),
    (14, "Mouse.LeftButton", false),
    (50, "Key.S", true),
    (90, "Mouse.LeftButton", true),
    (95, "Mouse.LeftButton", false),
    (150, "Key.S", false),
    (280, "Key.S", true),
    (290, "Key.D", true),
    (330, "Mouse.LeftButton", true),
    (370, "Key.S", false),
    (420, "Mouse.LeftButton", false),
    (430, "Key.D", false),
];

/// Of arena, or of a pile with this many bodies. Somebody plays both.
pub fn hashes(bodies: Option<u16>, ticks: u64) -> Result<Vec<u64>> {
    if let Some(bodies) = bodies {
        // A ball flies at the pile once a second.
        let played = run(Pile { bodies }, Orbit::new(bodies), ticks, |tick| {
            (tick % 60 == 30).then_some(("Key.B", true))
        });
        return Ok(played?.0);
    }
    Ok(arena(ticks)?.0)
}

/// The replay of the same run of arena, to check that one build can play what another recorded.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn replay(ticks: u64) -> Result<Vec<u8>> {
    arena(ticks)?.1.replay()
}

/// Plays a replay of arena again, such as one that the native player wrote. Says what
/// `kepler replay check` says, with the same state hash at the end.
///
/// # Errors
/// If it is another run, or of other documents than those of this build.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn check(bytes: &[u8]) -> Result<String> {
    use kepler_arena::{Arena, Input};
    use kepler_replay::Replay;
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let replay = Replay::<Input>::from_bytes(bytes)?;
    let seed = replay.header.seed;
    replay.fits(&setup.header(seed))?;
    let fresh = || Arena::new(&setup, seed);
    kepler_replay::play(&replay, fresh(), fresh)?;
    // A replay that reads has at least one.
    let hash = replay.hashes.last().copied().unwrap_or_default();
    let (ticks, snapshots) = (replay.ticks(), replay.snapshots.len());
    Ok(format!(
        "the run is the same: {ticks} ticks, {snapshots} snapshots, state hash {hash:016x} at the end"
    ))
}

/// The first line of a file of the hashes that a client restored from a server. `kepler replay
/// check --hashes` reads the lines after it: a tick and the state hash of its snapshot, in hex.
pub const RESTORED: &str = "# kepler-player: the state hash of each tick restored from the server";

/// Where the hashes of a client go if nobody says so.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const DEFAULT_RESTORED: &str = "arena.hashes";

/// The hashes that a client restored, as a file for `kepler replay check --hashes`.
#[must_use]
pub fn restored(ticks: &[(u64, u64)]) -> String {
    let mut text = format!("{RESTORED}\n");
    for (tick, hash) in ticks {
        text.push_str(&format!("{tick} {hash:016x}\n"));
    }
    text
}

fn arena(ticks: u64) -> Result<(Vec<u64>, Player<ArenaShow>)> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let follow = Follow::new(&setup);
    run(ArenaShow::new(setup), follow, ticks, |tick| {
        let now = ARENA.iter().find(|(at, ..)| *at == tick)?;
        Some((now.1, now.2))
    })
}

/// `keys` says which key goes down or up before a tick, at most one.
fn run<S: Show>(
    show: S,
    mut controls: impl Controls<S::Game>,
    ticks: u64,
    keys: impl Fn(u64) -> Option<(&'static str, bool)>,
) -> Result<(Vec<u64>, Player<S>)> {
    let mut player = Player::new(show);
    let hashes = (0..ticks)
        .map(|tick| {
            if let Some((key, down)) = keys(tick) {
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
    use kepler_arena::{Arena, Input};
    use kepler_replay::Replay;

    #[test]
    fn a_replay_has_the_states_that_were_played() {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let replay = Replay::<Input>::from_bytes(&replay(700).unwrap()).unwrap();
        assert_eq!(replay.fits(&setup.header(7)), Ok(()));
        let mut compared = 0;
        for (tick, hash) in (1..).zip(hashes(None, 700).unwrap()) {
            // The replay takes the hash of a tick after its inputs, and `hashes` before them.
            if replay.inputs_at(tick).count() == 0 {
                assert_eq!(replay.hashes[tick as usize], hash, "tick {tick}");
                compared += 1;
            }
        }
        assert!(compared > 680, "{compared}");
        assert_eq!(replay.snapshots.len(), 2);
        let fresh = || Arena::new(&setup, 7);
        kepler_replay::play(&replay, fresh(), fresh).unwrap();
    }

    #[test]
    fn a_replay_is_checked_here_as_natively() {
        let mut bytes = replay(300).unwrap();
        let said = check(&bytes).unwrap();
        let run = Replay::<Input>::from_bytes(&bytes).unwrap();
        let end = format!("state hash {:016x} at the end", run.hashes[300]);
        assert_eq!(
            said,
            format!("the run is the same: 300 ticks, 1 snapshots, {end}")
        );
        // The last byte is in the last hash.
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(check(&bytes).is_err());
    }

    #[test]
    fn a_replay_ends_where_the_player_is() {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut player = Player::new(ArenaShow::new(setup));
        player.input(vec![Input::Press("Fire".into())]);
        let size = |player: &Player<ArenaShow>| {
            let replay = Replay::<Input>::from_bytes(&player.replay().unwrap()).unwrap();
            (replay.last(), replay.inputs.len())
        };
        // No tick applied this one yet, so it isn't part of the run.
        assert_eq!(size(&player), (0, 0));
        player.step().unwrap();
        assert_eq!(size(&player), (1, 1));
        player.restart();
        assert_eq!(size(&player), (0, 0));
        let pile = Player::new(Pile { bodies: 1 }).replay().unwrap_err();
        assert_eq!(pile.to_string(), "only arena writes a replay");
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
        let pile = hashes(Some(5), 40).unwrap();
        let mut alone = Player::new(Pile { bodies: 5 });
        for (tick, hash) in pile.into_iter().enumerate() {
            alone.step().unwrap();
            // Tick 30 is the first with a ball.
            assert_eq!(hash == alone.hash().unwrap(), tick < 30, "{tick}");
        }
        let arena = hashes(None, 20).unwrap();
        assert_eq!(arena.len(), 20);
        let mut alone = Player::new(ArenaShow::new(Arc::new(
            Setup::from_texts(&DOCUMENTS).unwrap(),
        )));
        for (tick, hash) in arena.into_iter().enumerate() {
            alone.step().unwrap();
            assert_eq!(hash == alone.hash().unwrap(), tick < 10, "{tick}");
        }
    }
}
