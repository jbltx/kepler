//! The chase block in the testbed: walkers walk towards the nearest mark they perceive and stop
//! within reach. The test writes `chase_targets` itself, in place of a perception block.

mod support;

use kepler_ecs::Part;
use kepler_physics::Physics;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::Table;
use kepler_ugas::{EffectId, EffectSpec, apply_from_world};
use support::{
    apart, at, component, cooked, down, entity, native, number, perceive, perceive_numbers,
    seconds, start_with,
};

/// The default `ChaseSpeed` and `ChaseReach` of the block.
const SPEED: f64 = 3.0;
const REACH: f64 = 1.5;

#[test]
fn walks_to_the_nearest_it_perceives_and_stops_within_reach() {
    let mut runtime = native("nearest");
    // mark-1 is 8 m away, mark-2 6 m.
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    seconds(&mut runtime, 1);
    let [x, z] = at(&runtime, "walker-1");
    assert!(x.abs() < 0.01, "{x}");
    // About its speed, less what the floor takes.
    assert!((SPEED * 0.9..=SPEED + 0.05).contains(&z), "{z}");
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);

    seconds(&mut runtime, 2);
    let left = apart(&runtime, "walker-1", "mark-2");
    assert!((REACH - 0.05..=REACH).contains(&left), "{left}");
    let mark = number(entity(&runtime, "mark-2"));
    assert_eq!(
        component(&runtime, "chase_reached", "walker-1"),
        Some(vec![mark])
    );
    let facing = component(&runtime, "chase_facing", "walker-1").unwrap();
    assert!(
        facing[0].abs() < 0.01 && (facing[1] - 1.0).abs() < 0.01,
        "{facing:?}"
    );

    // It stays there.
    seconds(&mut runtime, 1);
    let later = apart(&runtime, "walker-1", "mark-2");
    assert!((later - left).abs() < 0.02, "{left} then {later}");
}

#[test]
fn who_perceives_nobody_stands_and_who_has_no_targets_is_left_alone() {
    let mut runtime = native("nobody");
    perceive(&mut runtime, "walker-1", &[]);
    seconds(&mut runtime, 1);
    assert!(apart(&runtime, "walker-1", "mark-1") > 7.99);
    assert_eq!(component(&runtime, "chase_facing", "walker-1"), None);
    // walker-2 has no `chase_targets`: the block doesn't touch it.
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);
}

#[test]
fn the_dead_are_not_chased_and_do_not_chase() {
    let mut runtime = native("dead");
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    down(&mut runtime, "mark-2");
    seconds(&mut runtime, 4);
    let left = apart(&runtime, "walker-1", "mark-1");
    assert!((REACH - 0.05..=REACH).contains(&left), "{left}");

    perceive(&mut runtime, "walker-2", &["mark-1"]);
    down(&mut runtime, "walker-2");
    seconds(&mut runtime, 1);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
}

#[test]
fn losing_sight_of_whom_it_reached_ends_the_reach() {
    let mut runtime = native("lost");
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    seconds(&mut runtime, 3);
    assert!(component(&runtime, "chase_reached", "walker-1").is_some());

    perceive(&mut runtime, "walker-1", &[]);
    seconds(&mut runtime, 1);
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);

    perceive(&mut runtime, "walker-1", &["mark-2"]);
    seconds(&mut runtime, 1);
    assert!(component(&runtime, "chase_reached", "walker-1").is_some());
    let who = entity(&runtime, "walker-1");
    runtime
        .world_mut()
        .part_mut::<Table>("chase_targets")
        .despawn(who);
    seconds(&mut runtime, 1);
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);
}

#[test]
fn numbers_that_are_no_entity_are_skipped() {
    let mut runtime = native("numbers");
    let (walker, one, two) = (
        entity(&runtime, "walker-2"),
        entity(&runtime, "mark-1"),
        entity(&runtime, "mark-2"),
    );
    // No number is an entity but itself: it goes to nobody.
    let wrong = vec![-1.0, 0.5, f64::MAX, number(walker)];
    perceive_numbers(runtime.world_mut(), walker, wrong.clone());
    seconds(&mut runtime, 1);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);

    let mut with = wrong;
    with.extend([number(two), number(one)]);
    perceive_numbers(runtime.world_mut(), walker, with);
    runtime.tick().unwrap();
    let facing = component(&runtime, "chase_facing", "walker-2").unwrap();
    // From (0, -10), mark-1 at (8, 0) is nearer than mark-2 at (0, 6).
    let length = 164_f64.sqrt();
    let towards = [8.0 / length, 10.0 / length];
    let off = (facing[0] - towards[0]).abs() + (facing[1] - towards[1]).abs();
    assert!(off < 0.01, "{facing:?}");
}

#[test]
fn whom_it_stands_right_under_it_reaches_and_keeps_its_facing() {
    let mut runtime = native("under");
    perceive(&mut runtime, "walker-2", &["lamp"]);
    seconds(&mut runtime, 1);
    let lamp = number(entity(&runtime, "lamp"));
    assert_eq!(
        component(&runtime, "chase_reached", "walker-2"),
        Some(vec![lamp])
    );
    // There was no way to turn to.
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
    let [x, z] = at(&runtime, "walker-2");
    assert!(x.abs() < 0.01 && (z + 10.0).abs() < 0.01, "{x}, {z}");
}

/// The margin inside the reach never sends an agent past whom it chases. Without a reach, or with
/// less than one, it walks up to right under the lamp, and stands there. A walker is a ball, which
/// rolls on a little: less than a millimetre.
#[test]
fn a_small_reach_never_walks_past_the_target() {
    for (reach, at_most) in [("NoReach", 1e-4), ("TinyReach", 0.005), ("LessReach", 1e-4)] {
        let mut runtime = native(&format!("small-{reach}"));
        let walker = entity(&runtime, "walker-2");
        let spec = EffectSpec::new(EffectId::of(reach));
        apply_from_world(runtime.world_mut(), walker, spec).unwrap();
        let mut physics = runtime.world_mut().part_mut::<Physics>(Physics::NAME);
        let mut beside = physics.transform(walker).unwrap();
        beside.position.x = 0.01;
        physics.set_transform(walker, beside).unwrap();
        drop(physics);
        perceive(&mut runtime, "walker-2", &["lamp"]);
        for _ in 0..120 {
            runtime.tick().unwrap();
            let [x, _] = at(&runtime, "walker-2");
            assert!((-1e-3..=0.0101).contains(&x), "{reach}: {x}");
        }
        let [x, _] = at(&runtime, "walker-2");
        assert!(x.abs() <= at_most, "{reach}: {x}");
        let reached = component(&runtime, "chase_reached", "walker-2");
        assert!(reached.is_some() || reach != "TinyReach", "{reach}");
    }
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("chase", &["Chase"], "agree-cook");
    let play = |mut runtime: Runtime| {
        perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
        perceive(&mut runtime, "walker-2", &["mark-1"]);
        (0..240)
            .map(|_| {
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("agree-native"));
    let wasm = play(start_with("chase", wasm, "agree-wasm"));
    assert_eq!(native, wasm);
}
