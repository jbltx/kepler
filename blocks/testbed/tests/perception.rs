//! The perception block in the testbed: a watcher sees those of another side within its range and
//! cone, and in sight, and holds one effect for each. The test writes `perception_side` and
//! `perception_facing` itself, as a game would.

mod support;

use kepler_ecs::Part;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::Table;
use kepler_ugas::{EffectId, EffectSpec, TagId, apply_from_world};
use support::{component, cooked, down, entity, native, number, start_with};

/// Ticks between two looks of one observer.
const PERIOD: u32 = 5;

fn set(runtime: &mut Runtime, name: &str, who: &str, value: &[f64]) {
    let who = entity(runtime, who);
    runtime
        .world_mut()
        .part_mut::<Table>(name)
        .insert(who, value.to_vec());
}

fn side(runtime: &mut Runtime, who: &[&str], side: f64) {
    for who in who {
        set(runtime, "perception_side", who, &[side]);
    }
}

/// The watcher on side 1, facing `[x, z]`, and the preys on side 2.
fn watch(runtime: &mut Runtime, facing: [f64; 2]) {
    side(runtime, &["watcher"], 1.0);
    side(runtime, &["prey-1", "prey-2", "prey-3", "prey-4"], 2.0);
    set(runtime, "perception_facing", "watcher", &facing);
}

fn ticks(runtime: &mut Runtime, ticks: u32) {
    for _ in 0..ticks {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

fn seen(runtime: &Runtime) -> Option<Vec<f64>> {
    component(runtime, "perception_seen", "watcher")
}

fn numbers(runtime: &Runtime, whom: &[&str]) -> Vec<f64> {
    whom.iter().map(|w| number(entity(runtime, w))).collect()
}

fn perceiving(runtime: &Runtime) -> usize {
    let watcher = entity(runtime, "watcher");
    let view = kepler_ugas::view(runtime.world(), watcher).unwrap();
    view.all_tag_count(TagId::of("State.Perceiving"))
}

#[test]
fn sees_those_of_another_side_in_its_range_and_cone() {
    let mut runtime = native("perception-cone");
    watch(&mut runtime, [0.0, 1.0]);
    ticks(&mut runtime, PERIOD);
    // prey-2 is 90 degrees off, prey-3 behind: only those ahead.
    let ahead = numbers(&runtime, &["prey-1", "prey-4"]);
    assert_eq!(seen(&runtime), Some(ahead.clone()));
    assert_eq!(perceiving(&runtime), 2);
    let handles = component(&runtime, "perception_handles", "watcher").unwrap();
    assert_eq!(handles.len(), 2);
    assert_ne!(handles[0], handles[1]);
    // It feeds the chase.
    assert_eq!(component(&runtime, "chase_targets", "watcher"), Some(ahead));
}

#[test]
fn nobody_of_its_own_side_and_nobody_without_a_side() {
    let mut runtime = native("perception-sides");
    watch(&mut runtime, [0.0, 1.0]);
    side(&mut runtime, &["prey-1"], 1.0);
    let prey = entity(&runtime, "prey-4");
    runtime
        .world_mut()
        .part_mut::<Table>("perception_side")
        .despawn(prey);
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(vec![]));
    assert_eq!(perceiving(&runtime), 0);
    // `[]`, not a removal: the chase stands rather than lets somebody else drive.
    assert_eq!(
        component(&runtime, "chase_targets", "watcher"),
        Some(vec![])
    );
}

#[test]
fn a_wall_hides() {
    let mut runtime = native("perception-wall");
    // prey-3 is 5 m behind, in range and straight in the cone, but the wall is in between.
    watch(&mut runtime, [0.0, -1.0]);
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(vec![]));

    // From the side, with the wall out of the way, it is seen.
    let watcher = entity(&runtime, "watcher");
    {
        let mut physics = runtime
            .world_mut()
            .part_mut::<kepler_physics::Physics>(kepler_physics::Physics::NAME);
        let mut at = physics.transform(watcher).unwrap();
        at.position.x = 23.0;
        at.position.z = -2.5;
        physics.set_transform(watcher, at).unwrap();
    }
    set(&mut runtime, "perception_facing", "watcher", &[-1.0, -1.0]);
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(numbers(&runtime, &["prey-3"])));
}

#[test]
fn losing_sight_of_one_removes_its_effect_alone() {
    let mut runtime = native("perception-lose");
    watch(&mut runtime, [0.0, 1.0]);
    ticks(&mut runtime, PERIOD);
    let handles = component(&runtime, "perception_handles", "watcher").unwrap();
    assert_eq!(perceiving(&runtime), 2);

    // The dead are seen by nobody.
    down(&mut runtime, "prey-1");
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(numbers(&runtime, &["prey-4"])));
    assert_eq!(perceiving(&runtime), 1);
    // prey-4 keeps the instance of its effect.
    assert_eq!(
        component(&runtime, "perception_handles", "watcher"),
        Some(vec![handles[1]])
    );
}

#[test]
fn it_looks_once_in_a_period() {
    let mut runtime = native("perception-period");
    watch(&mut runtime, [0.0, 1.0]);
    let mut first = None;
    for t in 1..=PERIOD {
        ticks(&mut runtime, 1);
        if first.is_none() && seen(&runtime).is_some() {
            first = Some(t);
        }
    }
    let first = first.expect("it looks within a period");
    // A prey that goes down stays seen until the next look, a period after the last.
    down(&mut runtime, "prey-1");
    let since = PERIOD - first;
    ticks(&mut runtime, PERIOD - 1 - since);
    assert_eq!(seen(&runtime).unwrap().len(), 2);
    ticks(&mut runtime, 1);
    assert_eq!(seen(&runtime).unwrap().len(), 1);
}

#[test]
fn the_dead_and_who_is_no_observer_see_nobody() {
    let mut runtime = native("perception-dead");
    watch(&mut runtime, [0.0, 1.0]);
    ticks(&mut runtime, PERIOD);
    down(&mut runtime, "watcher");
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(vec![]));
    assert_eq!(perceiving(&runtime), 0);

    let mut runtime = native("perception-gone");
    watch(&mut runtime, [0.0, 1.0]);
    ticks(&mut runtime, PERIOD);
    assert_eq!(perceiving(&runtime), 2);
    let watcher = entity(&runtime, "watcher");
    runtime
        .world_mut()
        .part_mut::<Table>("perception_facing")
        .despawn(watcher);
    ticks(&mut runtime, 1);
    assert_eq!(seen(&runtime), None);
    assert_eq!(component(&runtime, "perception_handles", "watcher"), None);
    assert_eq!(perceiving(&runtime), 0);
    assert_eq!(
        component(&runtime, "chase_targets", "watcher"),
        Some(vec![])
    );
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("perception", &["Perception"], "perception-agree-cook");
    let play = |mut runtime: Runtime| {
        watch(&mut runtime, [0.0, 1.0]);
        (0..120)
            .map(|t| {
                if t == 30 {
                    down(&mut runtime, "prey-1");
                }
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("perception-agree-native"));
    let wasm = play(start_with("perception", wasm, "perception-agree-wasm"));
    assert_eq!(native, wasm);
}

/// A sight shorter than the smallest sphere the physics takes sees nobody, and fails no tick.
#[test]
fn a_sight_below_a_millimetre_sees_nobody() {
    let mut runtime = native("perception-short");
    watch(&mut runtime, [0.0, 1.0]);
    let watcher = entity(&runtime, "watcher");
    let spec = EffectSpec::new(EffectId::of("HalfMillimetreSight"));
    apply_from_world(runtime.world_mut(), watcher, spec).unwrap();
    ticks(&mut runtime, PERIOD);
    assert_eq!(seen(&runtime), Some(vec![]));
    assert_eq!(perceiving(&runtime), 0);
}
