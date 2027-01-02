//! The lane block in the testbed: `lane-1` and `lane-2` stand 1.2 m apart on one line along +X,
//! from x = -5 to x = 5 at z = 200. Players 1 and 2 control them. The test writes `lane_line` and
//! `lane_face` itself, as a game would. `lane-3` stands on a line of its own at z = 203, and nobody
//! controls it.

mod support;

use std::collections::BTreeMap;
use std::fs;

use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::Physics;
use kepler_protocol::InputValue;
use kepler_protocol::playtest::{Script as Playtest, Step};
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use kepler_ugas::{AttributeId, EffectId, EffectSpec, activate_by_name, apply_from_world};
use support::{cooked, entity, here, native, number, start_with};

/// The line: from x = -5 to x = 5, at z = 200.
const LINE: [f64; 4] = [-5.0, 200.0, 5.0, 200.0];
/// The default `LaneSpeed` and `LaneJumpHeight`.
const SPEED: f64 = 3.0;
const HEIGHT: f64 = 1.0;
/// Where the centre of a unit is when it stands on the floor: half its box.
const STANDING: f64 = 0.4;
/// A sphere of 0.5 m, 1 m ahead, in set 2: the testbed's `Shove`.
const AHEAD: [f64; 5] = [2.0, 0.0, 0.0, 1.0, 0.5];

fn put(runtime: &mut Runtime, component: &str, who: &str, value: &[f64]) {
    let who = entity(runtime, who);
    let mut table = runtime.world_mut().part_mut::<Table>(component);
    table.insert(who, value.to_vec());
}

fn get(runtime: &Runtime, component: &str, who: &str) -> Option<Vec<f64>> {
    let who = entity(runtime, who);
    let table = runtime.world().part::<Table>(component);
    table.get(who).map(<[f64]>::to_vec)
}

/// The testbed with both units on the line, each facing the other.
fn lane(test: &str) -> Runtime {
    let mut runtime = native(test);
    setup(&mut runtime);
    runtime
}

fn setup(runtime: &mut Runtime) {
    for unit in ["lane-1", "lane-2"] {
        put(runtime, "lane_line", unit, &LINE);
    }
    let (one, two) = (entity(runtime, "lane-1"), entity(runtime, "lane-2"));
    put(runtime, "lane_face", "lane-1", &[number(two)]);
    put(runtime, "lane_face", "lane-2", &[number(one)]);
}

/// What players 1 and 2 hold, for `ticks` ticks: a player who holds a key sends it each tick.
fn hold(runtime: &mut Runtime, one: &[(&str, f64)], two: &[(&str, f64)], ticks: u32) {
    for _ in 0..ticks {
        send(runtime, one, two);
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

fn send(runtime: &mut Runtime, one: &[(&str, f64)], two: &[(&str, f64)]) {
    for (player, values) in [(1, one), (2, two)] {
        let values = values.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect();
        runtime.input(&Actions { player, values }).unwrap();
    }
}

fn place(runtime: &Runtime, who: &str) -> [f64; 3] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let p = physics.transform(entity(runtime, who)).unwrap().position;
    [f64::from(p.x), f64::from(p.y), f64::from(p.z)]
}

fn velocity(runtime: &Runtime, who: &str) -> [f64; 3] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let v = physics.velocity(entity(runtime, who)).unwrap();
    [f64::from(v.x), f64::from(v.y), f64::from(v.z)]
}

/// Where the unit's ahead, +Z of its own frame, points on the ground.
fn ahead(runtime: &Runtime, who: &str) -> [f64; 2] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let turn = physics.transform(entity(runtime, who)).unwrap().rotation;
    let way = turn.rotate(Vec3::Z);
    [f64::from(way.x), f64::from(way.z)]
}

fn teleport(runtime: &mut Runtime, who: &str, at: [f32; 3]) {
    let who = entity(runtime, who);
    let [x, y, z] = at;
    let to = Transform {
        position: Vec3::new(x, y, z),
        rotation: Quat::IDENTITY,
    };
    let mut physics = runtime.world_mut().part_mut::<Physics>(Physics::NAME);
    physics.set_transform(who, to).unwrap();
}

fn apply(runtime: &mut Runtime, who: &str, effect: &str) -> kepler_ugas::Handle {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of(effect));
    apply_from_world(runtime.world_mut(), who, spec)
        .unwrap()
        .handle
}

fn remove(runtime: &mut Runtime, who: &str, handle: kepler_ugas::Handle) {
    let who = entity(runtime, who);
    assert!(kepler_ugas::remove(runtime.world_mut(), who, handle).unwrap());
}

fn near(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

/// Lets the units settle on the floor.
fn settle(runtime: &mut Runtime) {
    hold(runtime, &[], &[], 10);
}

#[test]
fn a_player_walks_a_unit_to_both_sides_of_the_line_at_its_speed() {
    let mut runtime = lane("lane-walk");
    settle(&mut runtime);
    let [x0, _, _] = place(&runtime, "lane-1");
    // Toward the first end, -X, for a second.
    hold(&mut runtime, &[("LaneWalk", -1.0)], &[], 60);
    let [vx, _, vz] = velocity(&runtime, "lane-1");
    assert!(near(vx, -SPEED, 1e-3) && near(vz, 0.0, 1e-3), "{vx}, {vz}");
    let [x, _, z] = place(&runtime, "lane-1");
    // Physics steps before the systems, so the first tick doesn't move yet, and the floor's
    // friction takes a little of each step.
    assert!((-SPEED..=-SPEED * 0.95).contains(&(x - x0)), "{}", x - x0);
    assert!(near(z, 200.0, 1e-3), "{z}");

    // Released: it stops at once.
    hold(&mut runtime, &[], &[], 1);
    assert!(near(velocity(&runtime, "lane-1")[0], 0.0, 1e-3));
    let there = place(&runtime, "lane-1")[0];
    hold(&mut runtime, &[], &[], 30);
    assert!(near(place(&runtime, "lane-1")[0], there, 0.01));

    // Half way to the second end, +X, and beyond -1 to 1 as fast as 1.
    hold(&mut runtime, &[("LaneWalk", 0.5)], &[], 1);
    assert!(near(velocity(&runtime, "lane-1")[0], SPEED / 2.0, 1e-3));
    hold(&mut runtime, &[("LaneWalk", 7.0)], &[], 1);
    assert!(near(velocity(&runtime, "lane-1")[0], SPEED, 1e-3));

    // The speed is the unit's attribute.
    apply(&mut runtime, "lane-1", "LaneRush");
    hold(&mut runtime, &[("LaneWalk", -1.0)], &[], 1);
    assert!(near(velocity(&runtime, "lane-1")[0], -6.0, 1e-3));
}

#[test]
fn a_unit_jumps_to_its_height_from_the_ground_only() {
    for (effect, height) in [(None, HEIGHT), (Some("HighJump"), 2.0)] {
        let mut runtime = lane(&format!("lane-jump-{height}"));
        if let Some(effect) = effect {
            apply(&mut runtime, "lane-1", effect);
        }
        settle(&mut runtime);
        let floor = place(&runtime, "lane-1")[1];
        assert!(near(floor, STANDING, 0.02), "{floor}");
        // Holding the key: one jump until it lands.
        let mut highest = floor;
        let mut landed = None;
        for tick in 0..120 {
            hold(&mut runtime, &[("LaneJump", 1.0)], &[], 1);
            let y = place(&runtime, "lane-1")[1];
            highest = highest.max(y);
            if tick > 5 && y < floor + 0.01 && landed.is_none() {
                landed = Some(tick);
            }
        }
        let rose = highest - floor;
        // Physics steps in ticks, which takes a few centimetres off the top.
        assert!(near(rose, height, 0.1 * height), "{height}: {rose}");
        let landed = landed.expect("it lands");
        let flight = 2.0 * (2.0 * height / 9.81_f64).sqrt() * 60.0;
        assert!(near(f64::from(landed), flight, 4.0), "{landed} of {flight}");
    }

    // In the air, a press neither jumps again nor steers.
    let mut runtime = lane("lane-jump-air");
    settle(&mut runtime);
    hold(
        &mut runtime,
        &[("LaneJump", 1.0), ("LaneWalk", -1.0)],
        &[],
        1,
    );
    hold(&mut runtime, &[], &[], 10);
    let before = velocity(&runtime, "lane-1");
    hold(
        &mut runtime,
        &[("LaneJump", 1.0), ("LaneWalk", 1.0)],
        &[],
        1,
    );
    let after = velocity(&runtime, "lane-1");
    assert!(near(after[0], -SPEED, 0.05), "{after:?}");
    assert!(after[1] < before[1], "{before:?} then {after:?}");
}

/// The ground has a tolerance. A jump that hardly leaves it must not count as on the ground again
/// while it rises: held, the key would lift the unit higher and higher.
#[test]
fn a_held_key_never_lifts_a_unit_above_a_low_jump() {
    for (effect, least, most) in [("LowJump", 0.05, 0.11), ("NoJump", 0.0, 0.005)] {
        let mut runtime = lane(&format!("lane-{effect}"));
        apply(&mut runtime, "lane-1", effect);
        settle(&mut runtime);
        let floor = place(&runtime, "lane-1")[1];
        let mut rose = 0.0_f64;
        for _ in 0..60 {
            hold(&mut runtime, &[("LaneJump", 1.0)], &[], 1);
            rose = rose.max(place(&runtime, "lane-1")[1] - floor);
        }
        assert!((least..most).contains(&rose), "{effect}: {rose}");
    }
}

#[test]
fn a_unit_stays_on_the_line_and_between_its_ends() {
    let mut runtime = lane("lane-ends");
    settle(&mut runtime);
    // Far past the first end: it stops there.
    hold(&mut runtime, &[("LaneWalk", -1.0)], &[], 180);
    let [x, _, z] = place(&runtime, "lane-1");
    assert!(
        (-5.0..-4.99).contains(&x) && near(z, 200.0, 1e-3),
        "{x}, {z}"
    );
    // It walks no further than the end in a step: what friction leaves of it is slower still.
    assert!(velocity(&runtime, "lane-1")[0] > -0.6);
    hold(&mut runtime, &[("LaneWalk", -1.0)], &[], 60);
    assert!(place(&runtime, "lane-1")[0] >= -5.0);

    // Off the line and beyond the second end: back on it at the end, in the next tick.
    teleport(&mut runtime, "lane-2", [7.0, 0.4, 201.5]);
    hold(&mut runtime, &[], &[], 1);
    let [x, _, z] = place(&runtime, "lane-2");
    assert!(near(x, 5.0, 1e-3) && near(z, 200.0, 1e-3), "{x}, {z}");
}

#[test]
fn units_do_not_pass_through_each_other_on_the_ground() {
    let mut runtime = lane("lane-no-pass");
    settle(&mut runtime);
    // Each walks into the other, then one pushes on for three seconds.
    hold(
        &mut runtime,
        &[("LaneWalk", 1.0)],
        &[("LaneWalk", -1.0)],
        60,
    );
    hold(&mut runtime, &[("LaneWalk", 1.0)], &[], 180);
    let (one, two) = (place(&runtime, "lane-1"), place(&runtime, "lane-2"));
    // Boxes of 0.8 m: their centres stay that far apart, less what physics lets them sink in.
    assert!(two[0] - one[0] > 0.75, "{one:?}, {two:?}");
    for at in [one, two] {
        assert!(
            near(at[1], STANDING, 0.05) && near(at[2], 200.0, 1e-3),
            "{at:?}"
        );
    }
}

#[test]
fn a_unit_faces_the_one_it_is_set_to_face_unless_a_tag_keeps_it_turned() {
    let mut runtime = lane("lane-face");
    settle(&mut runtime);
    // Each faces the other: lane-1 the second end, +X, and lane-2 the first.
    assert_eq!(get(&runtime, "lane_facing", "lane-1"), Some(vec![1.0]));
    assert_eq!(get(&runtime, "lane_facing", "lane-2"), Some(vec![-1.0]));
    let [x, z] = ahead(&runtime, "lane-1");
    assert!(near(x, 1.0, 1e-4) && near(z, 0.0, 1e-4), "{x}, {z}");
    let [x, z] = ahead(&runtime, "lane-2");
    assert!(near(x, -1.0, 1e-4) && near(z, 0.0, 1e-4), "{x}, {z}");

    // A move keeps it turned: lane-2 jumps to the other side meanwhile.
    let sweeping = apply(&mut runtime, "lane-1", "Sweeping");
    teleport(&mut runtime, "lane-2", [-3.0, 0.4, 200.0]);
    hold(&mut runtime, &[], &[], 1);
    assert_eq!(get(&runtime, "lane_facing", "lane-1"), Some(vec![1.0]));
    assert!(near(ahead(&runtime, "lane-1")[0], 1.0, 1e-4));
    // So does MoveStop.
    remove(&mut runtime, "lane-1", sweeping);
    let halt = apply(&mut runtime, "lane-1", "Halt");
    hold(&mut runtime, &[], &[], 1);
    assert_eq!(get(&runtime, "lane_facing", "lane-1"), Some(vec![1.0]));

    // Free again: it turns to the first end.
    remove(&mut runtime, "lane-1", halt);
    hold(&mut runtime, &[], &[], 1);
    assert_eq!(get(&runtime, "lane_facing", "lane-1"), Some(vec![-1.0]));
    let [x, z] = ahead(&runtime, "lane-1");
    assert!(near(x, -1.0, 1e-4) && near(z, 0.0, 1e-4), "{x}, {z}");

    // Set to face itself, it keeps the way it faces.
    let own = number(entity(&runtime, "lane-1"));
    put(&mut runtime, "lane_face", "lane-1", &[own]);
    teleport(&mut runtime, "lane-2", [3.0, 0.4, 200.0]);
    hold(&mut runtime, &[], &[], 1);
    assert_eq!(get(&runtime, "lane_facing", "lane-1"), Some(vec![-1.0]));
}

#[test]
fn a_move_keeps_a_unit_from_walking_and_jumping() {
    let mut runtime = lane("lane-still");
    settle(&mut runtime);
    hold(&mut runtime, &[("LaneWalk", -1.0)], &[], 10);
    apply(&mut runtime, "lane-1", "Sweeping");
    // It stops on the ground, and neither walks nor jumps.
    hold(
        &mut runtime,
        &[("LaneWalk", -1.0), ("LaneJump", 1.0)],
        &[],
        1,
    );
    let v = velocity(&runtime, "lane-1");
    assert!(near(v[0], 0.0, 1e-3), "{v:?}");
    let y = place(&runtime, "lane-1")[1];
    hold(
        &mut runtime,
        &[("LaneWalk", -1.0), ("LaneJump", 1.0)],
        &[],
        30,
    );
    assert!(near(place(&runtime, "lane-1")[1], y, 0.01));
}

/// #1042: a system that sets a unit's velocity each tick overrides the push of a hit. The lane
/// leaves it be while the unit has MoveStop, which the testbed's Shove gives for 6 ticks.
#[test]
fn a_push_from_hits_carries_a_unit_along_the_lane() {
    let mut runtime = lane("lane-push");
    put(&mut runtime, "hits_spheres", "lane-1", &AHEAD);
    put(&mut runtime, "hits_target", "lane-2", &[]);
    settle(&mut runtime);
    let x0 = place(&runtime, "lane-2")[0];
    let who = entity(&runtime, "lane-1");
    activate_by_name(
        runtime.world_mut(),
        who,
        kepler_ugas::AbilityId::of("Shove"),
        None,
    )
    .unwrap();
    // Player 2 sends nothing: without MoveStop, the lane would stop lane-2 on the ground.
    let mut pushed = vec![];
    for _ in 0..12 {
        hold(&mut runtime, &[], &[], 1);
        pushed.push(velocity(&runtime, "lane-2")[0]);
    }
    assert!(
        pushed.iter().filter(|v| **v > 2.0).count() >= 5,
        "{pushed:?}"
    );
    let x = place(&runtime, "lane-2")[0];
    assert!(x - x0 > 0.3, "{}", x - x0);
    // Once MoveStop is gone, it stands again.
    assert!(near(*pushed.last().unwrap(), 0.0, 1e-3), "{pushed:?}");
    assert!(near(place(&runtime, "lane-2")[2], 200.0, 1e-3));
}

#[test]
fn a_unit_that_nobody_controls_keeps_its_velocity_along_the_line() {
    let mut runtime = lane("lane-nobody");
    put(
        &mut runtime,
        "lane_line",
        "lane-3",
        &[-5.0, 203.0, 5.0, 203.0],
    );
    settle(&mut runtime);
    // Another system moves it, also off the line: the lane keeps what goes along it.
    let who = entity(&runtime, "lane-3");
    let mut physics = runtime.world_mut().part_mut::<Physics>(Physics::NAME);
    physics.set_velocity(who, Vec3::new(2.0, 0.0, 1.0)).unwrap();
    drop(physics);
    hold(
        &mut runtime,
        &[("LaneWalk", -1.0)],
        &[("LaneWalk", -1.0)],
        1,
    );
    let [x, _, z] = velocity(&runtime, "lane-3");
    assert!(x > 1.5 && near(z, 0.0, 1e-3), "{x}, {z}");
    assert!(near(place(&runtime, "lane-3")[2], 203.0, 1e-3));
}

/// The failure of the next tick after `change`.
fn failure(test: &str, change: impl Fn(&mut Runtime)) -> String {
    let mut runtime = lane(test);
    change(&mut runtime);
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    failures[0].clone()
}

#[test]
fn a_wrong_line_or_face_fails_the_system() {
    let text = failure("lane-short", |r| put(r, "lane_line", "lane-1", &[1.0, 2.0]));
    assert!(text.contains("holds 2 numbers: give 4"), "{text}");
    let text = failure("lane-point", |r| {
        put(r, "lane_line", "lane-1", &[1.0, 2.0, 1.0, 2.0]);
    });
    assert!(text.contains("give two ends at least 1 mm apart"), "{text}");
    for face in [&[0.5][..], &[-1.0], &[1.0, 2.0]] {
        let text = failure("lane-face-wrong", |r| put(r, "lane_face", "lane-1", face));
        assert!(text.contains("`lane_face` of entity"), "{face:?}: {text}");
    }
}

/// What one player holds in a tick.
type Held = &'static [(&'static str, f64)];

/// Inputs by the tick, so that a replay sends the same.
fn script(tick: u32) -> (Held, Held) {
    match tick {
        0..20 => (&[("LaneWalk", -1.0)], &[("LaneWalk", 1.0)]),
        20..25 => (&[("LaneJump", 1.0), ("LaneWalk", 1.0)], &[]),
        25..80 => (&[("LaneWalk", 1.0)], &[("LaneWalk", -0.5)]),
        _ => (&[], &[("LaneJump", 1.0)]),
    }
}

fn play(runtime: &mut Runtime, ticks: std::ops::Range<u32>) -> Vec<u64> {
    ticks
        .map(|tick| {
            let (one, two) = script(tick);
            hold(runtime, one, two, 1);
            runtime.world().hash().unwrap()
        })
        .collect()
}

/// A rollback loads a snapshot and plays the same inputs again; a restore loads it in a new
/// runtime. Both give the hashes of the first run, also in the middle of a jump.
#[test]
fn it_goes_on_the_same_after_a_rollback_and_a_restore() {
    let mut runtime = lane("lane-snapshot");
    play(&mut runtime, 0..22);
    let before = runtime.world().save().unwrap();
    let first = play(&mut runtime, 22..120);

    runtime.world_mut().load(&before).unwrap();
    assert_eq!(play(&mut runtime, 22..120), first);

    let mut fresh = native("lane-snapshot-fresh");
    fresh.world_mut().load(&before).unwrap();
    assert_eq!(play(&mut fresh, 22..120), first);
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("lane", &["Lane"], "lane-agree-cook");
    let go = |mut runtime: Runtime| {
        setup(&mut runtime);
        play(&mut runtime, 0..120)
    };
    let native = go(native("lane-agree-native"));
    let wasm = go(start_with("lane", wasm, "lane-agree-wasm"));
    assert_eq!(native, wasm);
}

/// The block's playtest, played on the testbed as `kepler play` plays it: each step's values hold
/// until another step sets them. Every `expect` holds.
#[test]
fn the_playtest_gives_what_it_expects() {
    let path = here().join("../lane/playtests/walk-and-jump.json");
    let playtest: Playtest = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    let mut runtime = lane("lane-playtest");
    let mut held: BTreeMap<u32, BTreeMap<String, f64>> = BTreeMap::new();
    let mut checked = 0;
    for step in playtest.steps() {
        match step {
            Step::Set(set) => {
                let values = held.entry(set.player).or_default();
                for (action, value) in &set.set {
                    let InputValue::One(value) = value else {
                        panic!("{} takes one number", action.as_str());
                    };
                    values.insert(action.as_str().to_owned(), *value);
                }
            }
            Step::Advance(advance) => {
                let ticks = (advance.advance.get() * 60.0).round() as u64;
                for _ in 0..ticks {
                    for (player, values) in &held {
                        let values = values.clone();
                        runtime
                            .input(&Actions {
                                player: *player,
                                values,
                            })
                            .unwrap();
                    }
                    runtime.tick().unwrap();
                }
                assert_eq!(runtime.take_failures(), Vec::<String>::new());
            }
            Step::Observe(_) => {}
            Step::Expect(expect) => {
                let who = runtime.entity(expect.expect.as_str()).unwrap();
                let view = kepler_ugas::view(runtime.world(), who).unwrap();
                for (attribute, want) in &expect.attributes {
                    let got = view.current(AttributeId::of(attribute.as_str()));
                    assert_eq!(got, Some(want.get()), "{}", attribute.as_str());
                    checked += 1;
                }
            }
            other => panic!("no step for the testbed: {other:?}"),
        }
    }
    assert!(checked > 0);
    // It walked lane-1 to the first end and back, and jumped: it stands on the line again.
    let [_, y, z] = place(&runtime, "lane-1");
    assert!(near(y, STANDING, 0.02) && near(z, 200.0, 1e-3), "{y}, {z}");
}
