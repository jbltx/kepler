//! The whole game is one world: snapshots, hashes and replays hold all of it.

use kepler_arena::{Arena, DOCUMENTS, Input, NotTaken, Setup};
use kepler_replay::why::{Explain, why};
use kepler_replay::{Game, Recorder, Replay, play};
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
    // The goblins chase the hero, so who the second spell hits depends on where they got to.
    assert!(arena.value("goblin-1", "Health").unwrap() < 60.0);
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
    let header = setup.header(7);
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

    let burn = why(&replay, fresh, "player-1.Health", 120, 9).unwrap();
    let by: Vec<_> = burn.changes.iter().map(|c| c.by.to_string()).collect();
    assert!(!by.is_empty());
    let entered = burn.changes[0].tick;
    let lava = format!("LavaBurnEffect, applied at tick {entered} by region LavaPit");
    assert!(by.iter().all(|by| *by == lava), "{by:?}");
}

/// The hash of these texts.
fn content(texts: &[(&str, &str)]) -> u64 {
    Setup::from_texts(texts).unwrap().header(7).content
}

#[test]
fn the_content_hash_is_that_of_the_values() {
    let hash = content(&DOCUMENTS);
    let mut other = DOCUMENTS;
    other.reverse();
    other[0].0 = "a_new_name.yaml";
    assert_eq!(content(&other), hash);

    let swap = |from: &str, to: &str| {
        let mut texts = DOCUMENTS;
        let (_, text) = texts.iter_mut().find(|(_, t)| t.contains(from)).unwrap();
        let changed = text.replacen(from, to, 1);
        *text = &changed;
        content(&texts)
    };
    let hit = "  - attribute: Health\n    operation: Add\n    magnitude:\n      type: ScalableFloat\n      value: -1.0\n      curve: DamageByLevel\n";
    let same = [
        "  - operation: Add\n    magnitude:\n      value: -1\n      type: ScalableFloat\n      curve: DamageByLevel\n    attribute: Health\n",
        "  # Ouch!\n  - { attribute: Health, operation: Add, magnitude: { type: ScalableFloat, value: -1.00, curve: DamageByLevel } }\n",
    ];
    for same in same {
        assert_eq!(swap(hit, same), hash, "{same}");
    }
    let mut hashes = vec![hash];
    for (from, to) in [
        ("value: -1.0\n", "value: -1.5\n"),
        ("{ in: 1, out: 25 }", "{ in: 1, out: 26 }"),
        ("displayName: Burning", "displayName: Hot"),
        ("executeOnApplication: true", "executeOnApplication: false"),
        ("  - State.Disarmed.Magic\n", ""),
        // The same tags in another order. Only that of keys means nothing.
        (
            "  - Ability.Magic.Fireball\n  - Ability.Offensive\n",
            "  - Ability.Offensive\n  - Ability.Magic.Fireball\n",
        ),
    ] {
        let hash = swap(from, to);
        assert!(!hashes.contains(&hash), "{to}");
        hashes.push(hash);
    }
}

#[test]
fn a_run_goes_on_with_other_rules_but_not_with_another_start() {
    let before = setup();
    let next = |file: &str, from: &str, to: &str| {
        let mut texts = DOCUMENTS;
        let (_, text) = texts.iter_mut().find(|(name, _)| *name == file).unwrap();
        assert!(text.contains(from), "{file} has no {from:?}");
        let changed = text.replacen(from, to, 1);
        *text = &changed;
        Setup::from_texts(&texts).unwrap().can_follow(&before)
    };
    assert_eq!(before.can_follow(&before), Ok(()));
    let strong = next("damage_by_level_curve.yaml", "out: 25", "out: 40");
    assert_eq!(strong, Ok(()));
    let scene = "arena_scene.yaml";
    for (file, from, to, what) in [
        (scene, "[5, 0, 3]", "[6, 0, 3]", "the placements or regions"),
        (scene, "radius: 4", "radius: 5", "the placements or regions"),
        (
            "arena_controllers.yaml",
            "baseValue: 5.0",
            "baseValue: 6.0",
            "of `Goblin`",
        ),
        (
            "arena_controllers.yaml",
            "    level: 1\n",
            "    level: 2\n",
            "of `PlayerCharacter`",
        ),
        (
            "goblin_behavior.yaml",
            "defaultBaseValue: 6.0",
            "defaultBaseValue: 7.0",
            "by themselves",
        ),
        (
            "goblin_behavior.yaml",
            "name: GoblinBehavior\n",
            "name: OgreBehavior\n",
            "by themselves",
        ),
        (
            "goblin_perceiving.yaml",
            "  - State.Perceiving\nmetadata",
            "  - State.Combat\nmetadata",
            "`State.Perceiving`",
        ),
        (
            "goblin_perceiving.yaml",
            "displayName: Perceiving",
            "displayName: Aware",
            "`State.Perceiving`",
        ),
    ] {
        let why = next(file, from, to).unwrap_err();
        assert!(why.contains(what), "{why}");
    }
}

#[test]
fn a_state_needs_the_effects_that_it_has() {
    let setup = setup();
    let mut arena = Arena::new(&setup, 7);
    arena.input(&Input::Press("Fire".into())).unwrap();
    let state = arena.world().save().unwrap();
    let mut texts = DOCUMENTS.map(|(name, text)| (name, text.to_owned()));
    for (_, text) in &mut texts {
        *text = text.replace("FireballCooldown_5s", "FireballCooldown_9s");
    }
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    let mut other = Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7);
    assert_eq!(other.check(), Ok(()));
    other.world_mut().load(&state).unwrap();
    assert!(other.check().is_err());
}

#[test]
fn the_state_reads_by_name() {
    let mut arena = Arena::new(&setup(), 7);
    let shown = |arena: &Arena| {
        let values = arena.values().into_iter();
        let all = values.map(|(place, value)| (place.to_string(), value.to_string()));
        all.collect::<BTreeMap<_, _>>()
    };
    let start = shown(&arena);
    assert_eq!(start["goblin-1.Health"], "60");
    assert_eq!(start["goblin-1.Health.base"], "60");
    assert_eq!(start["goblin-1 (position)"], "5, 0, 3");
    assert_eq!(start["player-1 (regions)"], "");
    arena.input(&Input::Move([0.0, -1.0])).unwrap();
    for _ in 0..100 {
        arena.tick().unwrap();
    }
    let burning = shown(&arena);
    assert_eq!(burning["player-1 (regions)"], "LavaPit");
    let effects = &burning["player-1 (active effects)"];
    assert!(effects.contains("LavaBurnEffect"), "{effects}");
    assert_eq!(burning["goblin-1 (position)"].split(", ").count(), 3);

    let texts =
        DOCUMENTS.map(|(name, text)| (name, text.replace("    instanceId: goblin-2\n", "")));
    let texts: Vec<_> = texts
        .iter()
        .map(|(name, text)| (*name, &text[..]))
        .collect();
    let arena = Arena::new(&Arc::new(Setup::from_texts(&texts).unwrap()), 7);
    let nameless = arena.entity("placements/2").unwrap();
    assert_eq!(
        Explain::name(&arena, nameless).as_deref(),
        Some("placements/2")
    );
    assert_eq!(shown(&arena)["\"placements/2\".Health"], "100");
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
