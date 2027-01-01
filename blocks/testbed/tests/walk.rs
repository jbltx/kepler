//! The walk block in the testbed: a player walks the strider with two axis actions. The test
//! writes `walk_driver` and `walk_facing` itself, as a game would.

mod support;

use std::collections::BTreeMap;

use kepler_physics::Physics;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use kepler_ugas::{EffectId, EffectSpec, apply_from_world};
use support::{at, cooked, entity, native, start_with};

/// The default `WalkSpeed`, and the one of the testbed's `Slow`.
const SPEED: f64 = 4.0;
const SLOW: f64 = 1.0;
/// Where the strider starts, on the ground.
const START: [f64; 2] = [0.0, 30.0];

fn set(runtime: &mut Runtime, name: &str, who: &str, value: &[f64]) {
    let who = entity(runtime, who);
    runtime
        .world_mut()
        .part_mut::<Table>(name)
        .insert(who, value.to_vec());
}

fn drive(runtime: &mut Runtime, player: f64) {
    set(runtime, "walk_driver", "strider", &[player]);
}

/// Holds the actions for `ticks` ticks: a player who holds a key sends it each tick.
fn hold(runtime: &mut Runtime, values: &[(&str, f64)], ticks: u32) {
    let values: BTreeMap<String, f64> = values.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect();
    for _ in 0..ticks {
        let actions = Actions {
            player: 0,
            values: values.clone(),
        };
        runtime.input(&actions).unwrap();
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

/// Along the ground: `[x, z]`.
fn velocity(runtime: &Runtime) -> [f64; 2] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let v = physics.velocity(entity(runtime, "strider")).unwrap();
    [f64::from(v.x), f64::from(v.z)]
}

fn near(a: [f64; 2], b: [f64; 2]) -> bool {
    (a[0] - b[0]).abs() < 1e-3 && (a[1] - b[1]).abs() < 1e-3
}

/// How far the strider went from where it started, along the ground.
fn moved(runtime: &Runtime) -> [f64; 2] {
    let [x, z] = at(runtime, "strider");
    [x - START[0], z - START[1]]
}

#[test]
fn a_player_walks_the_unit_forward_at_its_speed_and_it_stops_when_released() {
    let mut runtime = native("walk-forward");
    drive(&mut runtime, 0.0);
    hold(&mut runtime, &[("WalkForward", 1.0)], 60);
    let v = velocity(&runtime);
    assert!(near(v, [0.0, -SPEED]), "{v:?}");
    // A second at 4 m/s, ahead along -Z.
    let [x, z] = moved(&runtime);
    assert!(x.abs() < 0.01, "{x}");
    assert!((-SPEED - 0.05..=-SPEED * 0.95).contains(&z), "{z}");

    // Released: it sends nothing, and the unit stops at once.
    hold(&mut runtime, &[], 1);
    assert!(near(velocity(&runtime), [0.0, 0.0]));
    let there = at(&runtime, "strider");
    hold(&mut runtime, &[], 60);
    let later = at(&runtime, "strider");
    let gone = (later[0] - there[0]).hypot(later[1] - there[1]);
    assert!(gone < 0.01, "{gone}");

    // Backwards, with -1.
    hold(&mut runtime, &[("WalkForward", -1.0)], 1);
    assert!(near(velocity(&runtime), [0.0, SPEED]));
    // A 0 is as good as nothing.
    hold(&mut runtime, &[("WalkForward", 0.0), ("WalkRight", 0.0)], 1);
    assert!(near(velocity(&runtime), [0.0, 0.0]));
}

#[test]
fn right_walks_along_x_and_both_at_once_walk_no_faster_than_one() {
    let mut runtime = native("walk-right");
    drive(&mut runtime, 0.0);
    hold(&mut runtime, &[("WalkRight", 1.0)], 1);
    assert!(near(velocity(&runtime), [SPEED, 0.0]));
    hold(&mut runtime, &[("WalkRight", -0.5)], 1);
    assert!(near(velocity(&runtime), [-SPEED / 2.0, 0.0]));

    let half = SPEED * 0.5_f64.sqrt();
    hold(&mut runtime, &[("WalkForward", 1.0), ("WalkRight", 1.0)], 1);
    let v = velocity(&runtime);
    assert!(near(v, [half, -half]), "{v:?}");
    // Beyond -1 to 1 walks as fast as 1, and a short way walks slower.
    hold(&mut runtime, &[("WalkForward", 5.0), ("WalkRight", 0.0)], 1);
    assert!(near(velocity(&runtime), [0.0, -SPEED]));
    hold(&mut runtime, &[("WalkForward", 0.3), ("WalkRight", 0.4)], 1);
    let v = velocity(&runtime);
    assert!(near(v, [SPEED * 0.4, -SPEED * 0.3]), "{v:?}");
}

#[test]
fn walk_facing_turns_the_way_ahead() {
    let mut runtime = native("walk-facing");
    drive(&mut runtime, 0.0);
    // Ahead along +X, of any length: its right is along +Z.
    set(&mut runtime, "walk_facing", "strider", &[3.0, 0.0]);
    hold(&mut runtime, &[("WalkForward", 1.0)], 1);
    assert!(near(velocity(&runtime), [SPEED, 0.0]));
    hold(&mut runtime, &[("WalkRight", 1.0)], 1);
    assert!(near(velocity(&runtime), [0.0, SPEED]));

    // Ahead along +Z: its right is along -X.
    set(&mut runtime, "walk_facing", "strider", &[0.0, 1.0]);
    hold(&mut runtime, &[("WalkRight", 1.0)], 1);
    assert!(near(velocity(&runtime), [-SPEED, 0.0]));

    // No way at all, or not two numbers: ahead along -Z.
    for facing in [&[0.0, 0.0][..], &[1.0][..]] {
        set(&mut runtime, "walk_facing", "strider", facing);
        hold(&mut runtime, &[("WalkForward", 1.0)], 1);
        assert!(near(velocity(&runtime), [0.0, -SPEED]), "{facing:?}");
    }
}

#[test]
fn the_speed_is_the_units_attribute_from_0_to_500() {
    // `WalkSpeed` under each effect, and the speed that it walks at.
    for (effect, speed) in [("Slow", SLOW), ("Rush", 500.0), ("Backward", 0.0)] {
        let mut runtime = native(&format!("walk-speed-{effect}"));
        drive(&mut runtime, 0.0);
        let who = entity(&runtime, "strider");
        let spec = EffectSpec::new(EffectId::of(effect));
        apply_from_world(runtime.world_mut(), who, spec).unwrap();
        hold(&mut runtime, &[("WalkForward", 1.0)], 1);
        let v = velocity(&runtime);
        assert!(near(v, [0.0, -speed]), "{effect}: {v:?}");
    }
}

#[test]
fn the_fastest_walk_leaves_room_for_the_fall() {
    // Physics refuses a velocity above 500 m/s, fall included: the walk gets what is left.
    for fall in [-20.0, -1.0, 30.0] {
        let mut runtime = native(&format!("walk-fastest-{fall}"));
        drive(&mut runtime, 0.0);
        let who = entity(&runtime, "strider");
        let spec = EffectSpec::new(EffectId::of("Rush"));
        apply_from_world(runtime.world_mut(), who, spec).unwrap();
        runtime
            .world_mut()
            .part_mut::<Physics>(Physics::NAME)
            .set_velocity(who, kepler_math::Vec3::new(0.0, fall as f32, 0.0))
            .unwrap();
        // `hold` fails on a system that fails.
        hold(&mut runtime, &[("WalkForward", 1.0)], 1);
        let [x, z] = velocity(&runtime);
        let left = (500.0_f64 * 500.0 - fall * fall).sqrt();
        assert!(
            x.abs() < 1e-3 && (-left - 0.5..=-left * 0.98).contains(&z),
            "{fall}: {z}"
        );
    }
}

#[test]
fn a_unit_nobody_walks_is_left_alone() {
    let mut runtime = native("walk-nobody");
    // No driver: the actions move nothing, and the block doesn't stop what moves.
    let who = entity(&runtime, "strider");
    let pushed = kepler_math::Vec3::new(1.0, 0.0, 0.0);
    runtime
        .world_mut()
        .part_mut::<Physics>(Physics::NAME)
        .set_velocity(who, pushed)
        .unwrap();
    hold(&mut runtime, &[("WalkForward", 1.0)], 1);
    let [x, z] = velocity(&runtime);
    assert!(x > 0.5 && z.abs() < 1e-3, "{x}, {z}");

    // A driver that is no player who plays, or no whole number, walks nothing.
    for player in [1.0, 0.5, -1.0] {
        drive(&mut runtime, player);
        hold(&mut runtime, &[("WalkForward", 1.0)], 1);
        let [_, z] = velocity(&runtime);
        assert!(z.abs() < 1e-3, "{player}: {z}");
    }
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("walk", &["Walk"], "walk-agree-cook");
    let play = |mut runtime: Runtime| {
        drive(&mut runtime, 0.0);
        (0..240)
            .map(|tick| {
                let values: &[(&str, f64)] = match tick {
                    0..60 => &[("WalkForward", 1.0)],
                    60..120 => &[("WalkForward", 0.5), ("WalkRight", -1.0)],
                    120..150 => &[],
                    150..180 => {
                        set(&mut runtime, "walk_facing", "strider", &[1.0, 2.0]);
                        &[("WalkRight", 0.7)]
                    }
                    _ => &[("WalkForward", -1.0)],
                };
                hold(&mut runtime, values, 1);
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("walk-agree-native"));
    let wasm = play(start_with("walk", wasm, "walk-agree-wasm"));
    assert_eq!(native, wasm);
}
