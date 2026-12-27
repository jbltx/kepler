//! The whole game is one world: snapshots, hashes and replays hold all of it.

use kepler_arena::{Arena, DOCUMENTS, Input, NotTaken, Setup};
use kepler_replay::{Game, Header, Recorder, Replay, play};
use std::collections::BTreeMap;
use std::sync::Arc;

fn setup() -> Arc<Setup> {
    Arc::new(Setup::from_texts(&DOCUMENTS).unwrap())
}

/// Casts, walks into the lava while the spell flies, burns, and walks out again. By tick.
fn inputs() -> BTreeMap<u32, Vec<Input>> {
    BTreeMap::from([
        (3, vec![Input::Press("Fire".into())]),
        (5, vec![Input::Move([0.25, -1.0])]),
        (110, vec![Input::Move([0.0, 0.0])]),
        (150, vec![Input::Press("Fire".into())]),
        (190, vec![Input::Move([-0.5, 1.0])]),
        (260, vec![Input::Move([0.0, 0.0])]),
    ])
}
const TICKS: u32 = 340;

/// Runs from the current tick and returns the hash of each.
fn go(arena: &mut Arena, ticks: std::ops::Range<u32>) -> Vec<u64> {
    let inputs = inputs();
    ticks
        .map(|tick| {
            for input in inputs.get(&tick).into_iter().flatten() {
                arena.input(input).unwrap();
            }
            arena.tick().unwrap();
            arena.world().hash().unwrap()
        })
        .collect()
}

#[test]
fn a_restore_after_any_tick_goes_on_the_same_way() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    let mut snapshots = vec![arena.world().save().unwrap()];
    let mut hashes = vec![];
    for tick in 0..TICKS {
        hashes.extend(go(&mut arena, tick..tick + 1));
        snapshots.push(arena.world().save().unwrap());
    }
    // The run has something to lose: a spell that hit, and a burn that began and ended.
    assert_eq!(arena.value("goblin-1", "Health"), Some(35.0));
    let burnt = arena.value("player-1", "Health").unwrap();
    assert!(burnt < 95.0, "{burnt}");
    assert!(arena.regions_of("player-1").is_empty());

    for (tick, snapshot) in (0..=TICKS).zip(&snapshots) {
        // Another seed, so nothing can come from the fresh game.
        let mut other = Arena::new(&setup, 8);
        other.world_mut().load(snapshot).unwrap();
        // Long enough for a period of the lava. The last ones go to the end.
        let end = TICKS.min(tick + 90);
        let expected = &hashes[tick as usize..end as usize];
        assert_eq!(go(&mut other, tick..end), expected, "from tick {tick}");
    }
}

#[test]
fn a_replay_plays_again_from_its_bytes() {
    let setup = setup();
    let header = Header {
        build: kepler_replay::build(),
        content: 0,
        scripts: 0,
        seed: 7,
    };
    let mut recorder = Recorder::new(Arena::new(&setup, header.seed), header, 50);
    let inputs = inputs();
    for tick in 0..TICKS {
        for input in inputs.get(&tick).into_iter().flatten() {
            recorder.input(input.clone()).unwrap();
        }
        recorder.advance(1).unwrap();
    }
    let (replay, game) = recorder.finish().unwrap();
    let replay = Replay::from_bytes(&replay.to_bytes().unwrap()).unwrap();
    let fresh = || Arena::new(&setup, header.seed);
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash(), game.world().hash());
}

#[test]
fn an_input_that_makes_no_sense_is_refused_and_changes_nothing() {
    let mut arena = Arena::new(&setup(), 7);
    arena.input(&Input::Move([1.0, -1.0])).unwrap();
    let before = arena.world().hash().unwrap();
    for value in [
        [1.1, 0.0],
        [0.0, -1.1],
        [f32::NAN, 0.0],
        [0.0, f32::INFINITY],
    ] {
        let result = arena.input(&Input::Move(value));
        assert!(matches!(result, Err(NotTaken::Walk(_))), "{value:?}");
    }
    let jump = "Jump".to_owned();
    let result = arena.input(&Input::Press(jump.clone()));
    assert_eq!(result, Err(NotTaken::Action(jump)));
    let message = result.unwrap_err().to_string();
    assert_eq!(message, "no ability has the input `Jump`");
    assert_eq!(arena.world().hash().unwrap(), before);
}
