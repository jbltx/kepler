//! The hits block in the testbed. `striker` carries a sphere of 0.5 m, 1 m ahead, in sets 1 and 2,
//! and `struck` stands there. `turned` faces +X with `beside` there, and `left` and `right` face
//! each other. The testbed's `Tap` carries set 1, which adds 1 to Size, or 100 while the one hit
//! guards. Its `Shove` carries set 2, which pushes at 3 m/s and holds with `MoveStop` for 6 ticks.

mod support;

use kepler_math::{Quat, Vec3};
use kepler_physics::Physics;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::Table;
use kepler_ugas::{AttributeId, EffectId, EffectSpec, TagId, activate_by_name, apply_from_world};
use support::{at, cooked, entity, native, start_with};

/// A sphere of 0.5 m, 1 m ahead, in set 1 and in set 2.
const AHEAD: [f64; 10] = [1.0, 0.0, 0.0, 1.0, 0.5, 2.0, 0.0, 0.0, 1.0, 0.5];

fn put(runtime: &mut Runtime, component: &str, who: &str, value: &[f64]) {
    let who = entity(runtime, who);
    let mut table = runtime.world_mut().part_mut::<Table>(component);
    table.insert(who, value.to_vec());
}

/// The testbed with the shapes and the targets of the hits.
fn field(test: &str) -> Runtime {
    let mut runtime = native(test);
    setup(&mut runtime);
    runtime
}

fn setup(runtime: &mut Runtime) {
    for unit in ["striker", "turned", "left", "right"] {
        put(runtime, "hits_spheres", unit, &AHEAD);
    }
    for target in ["struck", "beside"] {
        put(runtime, "hits_target", target, &[]);
    }
    // Static bodies: no push moves them.
    for target in ["left", "right"] {
        put(runtime, "hits_target", target, &[0.0]);
    }
    for unit in ["left", "right"] {
        put(runtime, "moves_unit", unit, &[]);
    }
}

fn start(runtime: &mut Runtime, who: &str, ability: &str) {
    let who = entity(runtime, who);
    activate_by_name(
        runtime.world_mut(),
        who,
        kepler_ugas::AbilityId::of(ability),
        None,
    )
    .unwrap();
}

fn apply(runtime: &mut Runtime, who: &str, effect: &str) {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of(effect));
    apply_from_world(runtime.world_mut(), who, spec).unwrap();
}

fn size(runtime: &Runtime, who: &str) -> f64 {
    let who = entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.current(AttributeId::of("Size")).unwrap()
}

fn has(runtime: &Runtime, who: &str, tag: &str) -> bool {
    let who = entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.all_tag_count(TagId::of(tag)) > 0
}

/// `ticks` ticks, with `see` after each.
fn play<T>(runtime: &mut Runtime, ticks: usize, see: impl Fn(&Runtime) -> T) -> Vec<T> {
    let seen = (0..ticks)
        .map(|_| {
            runtime.tick().unwrap();
            see(runtime)
        })
        .collect();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    seen
}

#[test]
fn a_shape_hits_each_one_it_touches_once_for_each_move() {
    let mut runtime = field("hits-once");
    runtime.tick().unwrap();
    start(&mut runtime, "striker", "Tap");
    // 2 ticks of wind-up, then the first of the 3 active ones hits, and the others don't again.
    let seen = play(&mut runtime, 9, |r| size(r, "struck"));
    assert_eq!(seen, [1.0, 1.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0]);
    // The next move hits again. The floor, which the sphere touches too, can't be hit.
    start(&mut runtime, "striker", "Tap");
    play(&mut runtime, 9, |_| ());
    assert_eq!(size(&runtime, "struck"), 3.0);
    assert_eq!(size(&runtime, "striker"), 1.0);
    assert_eq!(size(&runtime, "beside"), 1.0);
}

#[test]
fn a_shape_turns_with_its_unit() {
    let mut runtime = field("hits-turned");
    runtime.tick().unwrap();
    start(&mut runtime, "turned", "Tap");
    play(&mut runtime, 9, |_| ());
    assert_eq!(size(&runtime, "beside"), 2.0);
    assert_eq!(size(&runtime, "struck"), 1.0);
}

#[test]
fn a_box_is_placed_and_turned_as_the_unit() {
    let mut runtime = field("hits-box");
    // No sphere: a box 1.2 m ahead, thin along +Z of the unit and wide along X.
    put(&mut runtime, "hits_spheres", "turned", &[]);
    put(
        &mut runtime,
        "hits_boxes",
        "turned",
        &[1.0, 0.0, 0.0, 1.2, 1.0, 0.2, 0.1],
    );
    runtime.tick().unwrap();
    start(&mut runtime, "turned", "Tap");
    play(&mut runtime, 9, |_| ());
    // Turned with the unit, it lies across its way ahead, and reaches the one 1.2 m beside it.
    assert_eq!(size(&runtime, "beside"), 2.0);
}

#[test]
fn a_unit_that_guards_takes_the_guarded_effect_instead() {
    let mut runtime = field("hits-guard");
    apply(&mut runtime, "struck", "Guarding");
    runtime.tick().unwrap();
    start(&mut runtime, "striker", "Tap");
    play(&mut runtime, 9, |_| ());
    assert_eq!(size(&runtime, "struck"), 101.0);
}

#[test]
fn a_hit_pushes_ahead_and_holds_with_move_stop_for_its_ticks() {
    let mut runtime = field("hits-push");
    runtime.tick().unwrap();
    let [x, z] = at(&runtime, "struck");
    start(&mut runtime, "striker", "Shove");
    // 1 tick of wind-up, then the hit: MoveStop holds from the tick of the hit, and 6 more.
    let held = play(&mut runtime, 12, |r| has(r, "struck", "MoveStop"));
    let mut expected = [false; 12];
    expected[1..8].fill(true);
    assert_eq!(held, expected);
    let [x2, z2] = at(&runtime, "struck");
    assert!(z2 - z > 0.02, "pushed ahead: {z} to {z2}");
    assert!((x2 - x).abs() < 1e-3, "not aside: {x} to {x2}");
}

/// Turned to face right down, rounding leaves a little of its way ahead along the ground. That is
/// no direction to push in.
#[test]
fn a_unit_that_faces_right_down_hits_without_a_push() {
    let mut runtime = field("hits-down");
    // What is above it in its own frame is ahead in the world, where `struck` stands.
    put(
        &mut runtime,
        "hits_spheres",
        "striker",
        &[2.0, 0.0, 1.0, 0.0, 0.5],
    );
    runtime.tick().unwrap();
    let striker = entity(&runtime, "striker");
    {
        let mut physics = runtime.world_mut().part_mut::<Physics>(Physics::NAME);
        let mut down = physics.transform(striker).unwrap();
        down.rotation = Quat::from_axis_angle(Vec3::X, std::f32::consts::FRAC_PI_2);
        physics.set_transform(striker, down).unwrap();
    }
    // Physics takes the turn in its next tick.
    runtime.tick().unwrap();
    let before = at(&runtime, "struck");
    start(&mut runtime, "striker", "Shove");
    let held = play(&mut runtime, 6, |r| has(r, "struck", "MoveStop"));
    assert!(held[3], "it still hits: {held:?}");
    let after = at(&runtime, "struck");
    let moved = (after[0] - before[0]).abs() + (after[1] - before[1]).abs();
    assert!(moved < 1e-3, "{before:?} to {after:?}");
}

#[test]
fn pushes_that_meet_in_one_tick_add_up() {
    let mut runtime = field("hits-pushes");
    // `turned` faces +X: 10 m back and 1.2 m to its left is where `struck` stands.
    put(
        &mut runtime,
        "hits_spheres",
        "turned",
        &[2.0, -1.2, 0.0, -10.0, 0.5],
    );
    runtime.tick().unwrap();
    let [x, z] = at(&runtime, "struck");
    // Active with set 2 and its push, as a move makes them, in both at once.
    for unit in ["striker", "turned"] {
        apply(&mut runtime, unit, "MoveActiveEffect");
        apply(&mut runtime, unit, "ShoveHits");
    }
    play(&mut runtime, 3, |_| ());
    let [x2, z2] = at(&runtime, "struck");
    assert!(x2 - x > 0.02 && z2 - z > 0.02, "{x}, {z} to {x2}, {z2}");
}

#[test]
fn a_push_above_what_physics_takes_is_shortened() {
    let mut runtime = field("hits-fling");
    runtime.tick().unwrap();
    let [_, z] = at(&runtime, "struck");
    apply(&mut runtime, "striker", "MoveActiveEffect");
    apply(&mut runtime, "striker", "Fling");
    // Physics moves it in the next tick.
    play(&mut runtime, 2, |_| ());
    let [_, z2] = at(&runtime, "struck");
    // A tick at close to 500 m/s, not 900.
    assert!((7.0..8.4).contains(&(z2 - z)), "{z} to {z2}");
}

/// Both do a Shove at once and reach each other in the same tick, with `first` started first.
fn trade(test: &str, first: &str, second: &str) -> Vec<([bool; 4], u64)> {
    let mut runtime = field(test);
    runtime.tick().unwrap();
    start(&mut runtime, first, "Shove");
    start(&mut runtime, second, "Shove");
    play(&mut runtime, 12, |r| {
        let tags = [
            has(r, "left", "MoveStop"),
            has(r, "right", "MoveStop"),
            has(r, "left", "Move"),
            has(r, "right", "Move"),
        ];
        (tags, r.world().hash().unwrap())
    })
}

#[test]
fn two_units_that_hit_each_other_in_one_tick_both_take_it_in_any_order() {
    let seen = trade("hits-trade", "left", "right");
    // The wind-up, then both hit and both stop in that tick.
    assert_eq!(seen[0].0, [false, false, true, true]);
    assert_eq!(seen[1].0, [true, true, false, false]);
    // UGAS keeps the order in which the moves started for a while. From the tick after the hit, the
    // worlds are the same bits.
    let swapped = trade("hits-trade-swapped", "right", "left");
    let tags = |seen: &[([bool; 4], u64)]| seen.iter().map(|s| s.0).collect::<Vec<_>>();
    assert_eq!(tags(&seen), tags(&swapped));
    assert_eq!(seen[2..], swapped[2..]);
}

#[test]
fn it_goes_on_the_same_after_a_snapshot_is_loaded() {
    let mut runtime = field("hits-snapshot");
    runtime.tick().unwrap();
    start(&mut runtime, "striker", "Tap");
    // In the active part, after the hit: the one it hit is in the world, and not hit again.
    play(&mut runtime, 3, |_| ());
    assert_eq!(size(&runtime, "struck"), 2.0);
    let before = runtime.world().save().unwrap();
    let go = |runtime: &mut Runtime| {
        (0..20)
            .map(|i| {
                if i == 10 {
                    start(runtime, "striker", "Shove");
                }
                runtime.tick().unwrap();
                (size(runtime, "struck"), runtime.world().hash().unwrap())
            })
            .collect::<Vec<_>>()
    };
    let first = go(&mut runtime);
    assert_eq!(first[19].0, 2.0);
    runtime.world_mut().load(&before).unwrap();
    assert_eq!(go(&mut runtime), first);
    let mut fresh = native("hits-snapshot-fresh");
    fresh.world_mut().load(&before).unwrap();
    assert_eq!(go(&mut fresh), first);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(fresh.take_failures(), Vec::<String>::new());
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("hits", &["Hits"], "hits-agree-cook");
    let go = |mut runtime: Runtime| {
        setup(&mut runtime);
        let hashes: Vec<_> = (0..60)
            .map(|i| {
                match i {
                    1 => start(&mut runtime, "striker", "Tap"),
                    5 => start(&mut runtime, "left", "Shove"),
                    6 => start(&mut runtime, "right", "Shove"),
                    15 => start(&mut runtime, "turned", "Shove"),
                    30 => start(&mut runtime, "striker", "Shove"),
                    _ => {}
                }
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect();
        assert_eq!(runtime.take_failures(), Vec::<String>::new());
        (hashes, size(&runtime, "struck"), size(&runtime, "beside"))
    };
    let native = go(native("hits-agree-native"));
    let wasm = go(start_with("hits", wasm, "hits-agree-wasm"));
    assert_eq!((native.1, native.2), (2.0, 1.0));
    assert_eq!(native, wasm);
}

/// The failure of the one tick after `change` and a Tap that is active.
fn failure(test: &str, change: impl Fn(&mut Runtime)) -> String {
    let mut runtime = field(test);
    runtime.tick().unwrap();
    start(&mut runtime, "striker", "Tap");
    play(&mut runtime, 2, |_| ());
    change(&mut runtime);
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    failures[0].clone()
}

#[test]
fn a_set_that_is_no_whole_number_fails_the_system() {
    let text = failure("hits-half-set", |r| apply(r, "striker", "HalfSet"));
    assert!(
        text.contains("has `HitSet` 1.5: give it a whole number"),
        "{text}"
    );
}

#[test]
fn a_shape_of_the_wrong_length_fails_the_system() {
    let text = failure("hits-length", |r| {
        put(r, "hits_spheres", "striker", &[1.0, 0.0, 0.0, 1.0]);
    });
    assert!(
        text.contains("`hits_spheres` of entity") && text.contains("holds 4 numbers: give 5"),
        "{text}"
    );
}

#[test]
fn a_shape_without_a_size_fails_the_system() {
    let text = failure("hits-no-size", |r| {
        put(
            r,
            "hits_boxes",
            "striker",
            &[1.0, 0.0, 0.0, 1.0, 0.5, 0.0, 0.5],
        );
    });
    assert!(
        text.contains("`hits_boxes` of entity") && text.contains("with a size of 0 or less"),
        "{text}"
    );
}

#[test]
fn a_unit_without_the_attribute_set_fails_the_system() {
    let mut runtime = field("hits-no-set");
    put(&mut runtime, "hits_spheres", "struck", &AHEAD);
    apply(&mut runtime, "struck", "MoveActiveEffect");
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("HitSet"), "{failures:?}");
}
