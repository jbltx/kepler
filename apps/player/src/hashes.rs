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
        return run(Pile { bodies }, Orbit::new(bodies), ticks, |tick| {
            (tick % 60 == 30).then_some(("Key.B", true))
        });
    }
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
) -> Result<Vec<u64>> {
    let mut player = Player::new(show);
    (0..ticks)
        .map(|tick| {
            if let Some((key, down)) = keys(tick) {
                player.input(controls.key(key, down));
            }
            player.step()?;
            player.hash()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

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
