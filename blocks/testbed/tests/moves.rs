//! The moves block in the testbed. The testbed's `Step` winds up for 5 ticks, is active for 3, with
//! the tag `Shine`, and recovers for 10. Its `Sweep` is only active, for 6. The first player's
//! `StepPress` starts `Step` on `mover`, and the testbed's `Halt` grants `MoveStop`.

mod support;

use std::collections::BTreeMap;

use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use kepler_ugas::{
    AbilityId, EffectId, EffectSpec, Handle, NotActivated, TagId, activate_by_name,
    apply_from_world,
};
use support::{cooked, entity, native, start_with};

/// What other blocks and the animation table read, in this order.
const TAGS: [&str; 6] = [
    "Move.Step",
    "Move.Sweep",
    "MovePart.WindUp",
    "MovePart.Active",
    "MovePart.Recovery",
    "Shine",
];

/// The tags of [`TAGS`] that `who` has, joined by `+`, or `-` for none.
fn tags(runtime: &Runtime, who: &str) -> String {
    let who = entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    let has: Vec<_> = TAGS
        .into_iter()
        .filter(|t| view.all_tag_count(TagId::of(t)) > 0)
        .collect();
    if has.is_empty() {
        "-".to_owned()
    } else {
        has.join("+")
    }
}

/// One tick, with the first player's `StepPress` at `press`.
fn tick(runtime: &mut Runtime, press: f64) {
    let values = BTreeMap::from([("StepPress".to_owned(), press)]);
    runtime.input(&Actions { player: 0, values }).unwrap();
    runtime.tick().unwrap();
}

/// The tags of `mover` after each of `ticks` ticks without a press.
fn timeline(runtime: &mut Runtime, ticks: usize) -> Vec<String> {
    let seen = (0..ticks)
        .map(|_| {
            tick(runtime, 0.0);
            tags(runtime, "mover")
        })
        .collect();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    seen
}

/// The tick in which the press comes, then [`timeline`].
fn press(runtime: &mut Runtime, ticks: usize) -> Vec<String> {
    tick(runtime, 1.0);
    let mut seen = vec![tags(runtime, "mover")];
    seen.extend(timeline(runtime, ticks - 1));
    seen
}

/// `count` times `tags`.
fn times(count: usize, tags: &str) -> Vec<String> {
    vec![tags.to_owned(); count]
}

fn unit(runtime: &mut Runtime, who: &str) {
    let who = entity(runtime, who);
    let mut table = runtime.world_mut().part_mut::<Table>("moves_unit");
    table.insert(who, vec![]);
}

fn apply(runtime: &mut Runtime, who: &str, effect: &str) -> Handle {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of(effect));
    apply_from_world(runtime.world_mut(), who, spec)
        .unwrap()
        .handle
}

fn start(runtime: &mut Runtime, ability: &str) -> Result<(), NotActivated> {
    let who = entity(runtime, "mover");
    activate_by_name(runtime.world_mut(), who, AbilityId::of(ability), None).map(|_| ())
}

#[test]
fn a_press_starts_the_move_and_each_part_holds_its_ticks() {
    let mut runtime = native("moves-parts");
    tick(&mut runtime, 0.0);
    let seen = press(&mut runtime, 20);
    // The press starts it at the start of its tick, before UGAS and the systems run: the tick of the
    // press is the first of the 5 of the wind-up.
    let mut expected = times(5, "Move.Step+MovePart.WindUp");
    expected.extend(times(3, "Move.Step+MovePart.Active+Shine"));
    expected.extend(times(10, "Move.Step+MovePart.Recovery"));
    expected.extend(times(2, "-"));
    assert_eq!(seen, expected);
}

#[test]
fn a_unit_does_one_move_at_a_time() {
    let mut runtime = native("moves-one");
    tick(&mut runtime, 0.0);
    start(&mut runtime, "Step").unwrap();
    timeline(&mut runtime, 9);
    assert_eq!(
        start(&mut runtime, "Sweep"),
        Err(NotActivated::BlockedByAbility)
    );
    assert_eq!(tags(&runtime, "mover"), "Move.Step+MovePart.Recovery");
    assert_eq!(timeline(&mut runtime, 10)[9], "-");
    start(&mut runtime, "Sweep").unwrap();
    // Started between two ticks, as a press is: the tick after it is the first of its 6.
    assert_eq!(tags(&runtime, "mover"), "Move.Sweep+MovePart.Active");
    let seen = timeline(&mut runtime, 7);
    let mut expected = times(6, "Move.Sweep+MovePart.Active");
    expected.push("-".to_owned());
    assert_eq!(seen, expected);
}

#[test]
fn move_stop_ends_the_move_in_its_tick_and_keeps_the_next_from_starting() {
    let mut runtime = native("moves-stop");
    unit(&mut runtime, "mover");
    tick(&mut runtime, 0.0);
    let seen = press(&mut runtime, 6);
    assert_eq!(seen[5], "Move.Step+MovePart.Active+Shine");

    let halt = apply(&mut runtime, "mover", "Halt");
    assert_eq!(timeline(&mut runtime, 1), ["-"]);
    // No part comes back, and a press starts nothing while it has MoveStop.
    assert_eq!(press(&mut runtime, 20), times(20, "-"));

    let mover = entity(&runtime, "mover");
    kepler_ugas::remove(runtime.world_mut(), mover, halt).unwrap();
    let seen = press(&mut runtime, 2);
    assert_eq!(seen, times(2, "Move.Step+MovePart.WindUp"));
}

#[test]
fn move_stop_ends_nothing_on_an_entity_without_moves_unit() {
    let mut runtime = native("moves-no-unit");
    tick(&mut runtime, 0.0);
    press(&mut runtime, 2);
    apply(&mut runtime, "mover", "Halt");
    assert_eq!(timeline(&mut runtime, 1), ["Move.Step+MovePart.WindUp"]);
}

#[test]
fn a_unit_whose_controller_lacks_the_stop_ability_fails_the_system() {
    let mut runtime = native("moves-no-stop");
    unit(&mut runtime, "mark-1");
    apply(&mut runtime, "mark-1", "Sweeping");
    apply(&mut runtime, "mark-1", "Halt");
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(
        failures[0].contains("has `MoveStop` and does a move, but can't stop it: grant `MoveStopAbility` to its controller"),
        "{failures:?}"
    );
}

#[test]
fn a_move_goes_on_the_same_after_a_snapshot_is_loaded() {
    let mut runtime = native("moves-snapshot");
    unit(&mut runtime, "mover");
    tick(&mut runtime, 0.0);
    press(&mut runtime, 3);
    let before = runtime.world().save().unwrap();
    let play = |runtime: &mut Runtime| {
        (0..30)
            .map(|i| {
                if i == 12 {
                    apply(runtime, "mover", "Halt");
                }
                tick(runtime, 0.0);
                (tags(runtime, "mover"), runtime.world().hash().unwrap())
            })
            .collect::<Vec<_>>()
    };
    let first = play(&mut runtime);
    assert_eq!(first[1].0, "Move.Step+MovePart.WindUp");
    assert_eq!(first[2].0, "Move.Step+MovePart.Active+Shine");
    assert_eq!(first[12].0, "-");
    runtime.world_mut().load(&before).unwrap();
    assert_eq!(play(&mut runtime), first);
    let mut fresh = native("moves-snapshot-fresh");
    fresh.world_mut().load(&before).unwrap();
    assert_eq!(play(&mut fresh), first);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(fresh.take_failures(), Vec::<String>::new());
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("moves", &["Moves"], "moves-agree-cook");
    let play = |mut runtime: Runtime| {
        unit(&mut runtime, "mover");
        let hashes: Vec<_> = (0..60)
            .map(|i| {
                if i == 30 {
                    apply(&mut runtime, "mover", "Halt");
                }
                tick(&mut runtime, f64::from(u8::from(i % 25 == 2)));
                runtime.world().hash().unwrap()
            })
            .collect();
        assert_eq!(runtime.take_failures(), Vec::<String>::new());
        (hashes, tags(&runtime, "mover"))
    };
    let native = play(native("moves-agree-native"));
    let wasm = play(start_with("moves", wasm, "moves-agree-wasm"));
    assert_eq!(native.1, "-");
    assert_eq!(native, wasm);
}
