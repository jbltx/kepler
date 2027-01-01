//! The minds block in the testbed: a player drives a walker by decisions, with the chase block
//! beside it. The test writes `mind_driver` and `chase_targets` itself, as a game would.

mod support;

use std::collections::BTreeMap;

use kepler_ecs::Part;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use support::{apart, at, component, cooked, down, entity, native, number, perceive, start_with};

/// The default `MindSpeed` and `ChaseReach`.
const SPEED: f64 = 3.0;
const REACH: f64 = 1.5;

const WALK: f64 = 1.0;
const CHASE: f64 = 2.0;
const STAND: f64 = 3.0;
/// What ends the `chase_targets` that a chase decision writes.
const OURS: f64 = -1.0;

fn forget(runtime: &mut Runtime, who: &str) {
    let who = entity(runtime, who);
    runtime
        .world_mut()
        .part_mut::<Table>("chase_targets")
        .despawn(who);
}

fn decided(runtime: &Runtime, who: &str) -> Option<Vec<f64>> {
    component(runtime, "mind_decision", who)
}

fn drive(runtime: &mut Runtime, who: &str, player: f64) {
    let who = entity(runtime, who);
    runtime
        .world_mut()
        .part_mut::<Table>("mind_driver")
        .insert(who, vec![player]);
}

fn send(runtime: &mut Runtime, player: u32, values: &[(&str, f64)]) {
    let values: BTreeMap<String, f64> = values.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect();
    runtime.input(&Actions { player, values }).unwrap();
}

fn ticks(runtime: &mut Runtime, ticks: u32) {
    for _ in 0..ticks {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

fn targets(runtime: &Runtime, who: &str) -> Option<Vec<f64>> {
    component(runtime, "chase_targets", who)
}

fn numbers(runtime: &Runtime, whom: &[&str]) -> Vec<f64> {
    whom.iter().map(|w| number(entity(runtime, w))).collect()
}

#[test]
fn a_walk_holds_for_two_seconds_then_the_unit_stands() {
    let mut runtime = native("walk");
    drive(&mut runtime, "walker-2", 0.0);
    // It perceives nobody: once the decision ends, the chase stands it.
    perceive(&mut runtime, "walker-2", &[]);
    // Longer than 1 along the ground walks as fast as 1.
    send(
        &mut runtime,
        0,
        &[("MindDecide", WALK), ("MindWalkX", 1.0), ("MindWalkZ", 1.0)],
    );
    ticks(&mut runtime, 1);
    let decision = component(&runtime, "mind_decision", "walker-2").unwrap();
    assert_eq!(decision, [WALK, 1.0, 1.0, 119.0]);
    let facing = component(&runtime, "chase_facing", "walker-2").unwrap();
    let half = 0.5_f64.sqrt();
    assert!((facing[0] - half).abs() < 1e-9 && (facing[1] - half).abs() < 1e-9);

    // Nothing new: it goes on its way.
    ticks(&mut runtime, 59);
    let [x, z] = at(&runtime, "walker-2");
    let along = (x * x + (z + 10.0).powi(2)).sqrt();
    assert!((SPEED * 0.9..=SPEED + 0.05).contains(&along), "{along}");

    ticks(&mut runtime, 61);
    assert_eq!(component(&runtime, "mind_decision", "walker-2"), None);
    let there = at(&runtime, "walker-2");
    ticks(&mut runtime, 60);
    let later = at(&runtime, "walker-2");
    let moved = (later[0] - there[0]).hypot(later[1] - there[1]);
    assert!(moved < 0.05, "{moved}");
}

#[test]
fn a_chase_takes_the_chase_over_and_gives_it_back() {
    let mut runtime = native("chase");
    drive(&mut runtime, "walker-1", 0.0);
    // By itself it walks to mark-2, the nearer.
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    let mark = number(entity(&runtime, "mark-1"));
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", mark)],
    );
    ticks(&mut runtime, 60);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![mark, OURS]));
    let [x, z] = at(&runtime, "walker-1");
    assert!(x > 2.0 && z.abs() < 0.01, "{x}, {z}");

    ticks(&mut runtime, 61);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    assert_eq!(component(&runtime, "mind_kept", "walker-1"), None);
    let had = numbers(&runtime, &["mark-1", "mark-2"]);
    assert_eq!(targets(&runtime, "walker-1"), Some(had));
    // It is by mark-1 now, the nearer of the two.
    ticks(&mut runtime, 120);
    let left = apart(&runtime, "walker-1", "mark-1");
    assert!((REACH - 0.05..=REACH).contains(&left), "{left}");
    let reached = component(&runtime, "chase_reached", "walker-1");
    assert_eq!(reached, Some(vec![mark]));
}

#[test]
fn what_is_written_while_a_decision_holds_comes_back_after() {
    let mut runtime = native("rewritten");
    drive(&mut runtime, "walker-1", 0.0);
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 1);
    // It had none, so a perception that looks now is what it gets back.
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    ticks(&mut runtime, 1);
    assert_eq!(targets(&runtime, "walker-1"), None);
    assert!(at(&runtime, "walker-1")[1].abs() < 0.01);

    // What it perceives now, it may chase.
    let mark = number(entity(&runtime, "mark-2"));
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", mark)],
    );
    ticks(&mut runtime, 1);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![mark, OURS]));
    ticks(&mut runtime, 120);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![mark]));
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
}

#[test]
fn a_new_decision_keeps_whom_the_unit_perceived_before_the_chase() {
    let mut runtime = native("replaced");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    let [one, two] = numbers(&runtime, &["mark-1", "mark-2"])[..] else {
        unreachable!()
    };
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", one)],
    );
    ticks(&mut runtime, 5);
    // A chase of the other one replaces it, then a stand: both still count as perceived.
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", two)],
    );
    ticks(&mut runtime, 5);
    assert_eq!(decided(&runtime, "walker-1").unwrap()[..2], [CHASE, two]);
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 5);
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", one)],
    );
    ticks(&mut runtime, 1);
    assert_eq!(decided(&runtime, "walker-1").unwrap()[..2], [CHASE, one]);
    assert_eq!(
        component(&runtime, "mind_kept", "walker-1"),
        Some(vec![1.0, one, two])
    );
    ticks(&mut runtime, 121);
    assert_eq!(decided(&runtime, "walker-1"), None);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![one, two]));
}

#[test]
fn a_perception_on_the_tick_a_decision_ends_is_what_comes_back() {
    let mut runtime = native("ending");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    let mark = number(entity(&runtime, "mark-1"));
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", mark)],
    );
    ticks(&mut runtime, 10);
    // Its target goes down, and the perception sees only the other one, on the same tick.
    down(&mut runtime, "mark-1");
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    ticks(&mut runtime, 1);
    assert_eq!(decided(&runtime, "walker-1"), None);
    assert_eq!(
        targets(&runtime, "walker-1"),
        Some(numbers(&runtime, &["mark-2"]))
    );

    // A decision that runs out, and a perception that changes on that tick.
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 120);
    assert_eq!(decided(&runtime, "walker-1").unwrap()[3], 0.0);
    perceive(&mut runtime, "walker-1", &[]);
    ticks(&mut runtime, 1);
    assert_eq!(decided(&runtime, "walker-1"), None);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![]));
}

#[test]
fn a_perception_that_narrows_to_the_target_or_clears_during_a_chase_counts() {
    let mut runtime = native("narrowed");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    let [one, two] = numbers(&runtime, &["mark-1", "mark-2"])[..] else {
        unreachable!()
    };
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", one)],
    );
    ticks(&mut runtime, 5);
    // It sees only the one it chases now: the other is no longer one it may chase.
    perceive(&mut runtime, "walker-1", &["mark-1"]);
    ticks(&mut runtime, 1);
    assert_eq!(
        component(&runtime, "mind_kept", "walker-1"),
        Some(vec![1.0, one])
    );
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", two)],
    );
    ticks(&mut runtime, 1);
    assert_eq!(decided(&runtime, "walker-1").unwrap()[..2], [CHASE, one]);
    ticks(&mut runtime, 121);
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![one]));

    // It perceives nobody now: after the chase, it gets nothing back.
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", one)],
    );
    ticks(&mut runtime, 5);
    forget(&mut runtime, "walker-1");
    ticks(&mut runtime, 1);
    assert_eq!(
        component(&runtime, "mind_kept", "walker-1"),
        Some(vec![0.0])
    );
    ticks(&mut runtime, 121);
    assert_eq!(decided(&runtime, "walker-1"), None);
    assert_eq!(targets(&runtime, "walker-1"), None);
}

#[test]
fn a_perception_that_sees_nobody_during_a_walk_or_stand_counts() {
    for kind in [WALK, STAND] {
        let mut runtime = native("cleared");
        drive(&mut runtime, "walker-1", 0.0);
        perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
        let one = number(entity(&runtime, "mark-1"));
        send(&mut runtime, 0, &[("MindDecide", kind), ("MindWalkX", 1.0)]);
        ticks(&mut runtime, 5);
        // It sees nobody now: whom it saw before it may no longer chase, nor get back.
        perceive(&mut runtime, "walker-1", &[]);
        ticks(&mut runtime, 1);
        assert_eq!(
            component(&runtime, "mind_kept", "walker-1"),
            Some(vec![1.0]),
            "{kind}"
        );
        send(
            &mut runtime,
            0,
            &[("MindDecide", CHASE), ("MindTarget", one)],
        );
        ticks(&mut runtime, 1);
        assert_eq!(decided(&runtime, "walker-1").unwrap()[0], kind);
        ticks(&mut runtime, 121);
        assert_eq!(decided(&runtime, "walker-1"), None);
        assert_eq!(targets(&runtime, "walker-1"), Some(vec![]), "{kind}");
    }
}

#[test]
fn a_stand_holds_the_unit_still() {
    let mut runtime = native("stand");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 60);
    assert!(at(&runtime, "walker-1")[1].abs() < 0.01);
    assert_eq!(targets(&runtime, "walker-1"), None);
    assert_eq!(
        component(&runtime, "mind_kept", "walker-1"),
        Some(vec![1.0, number(entity(&runtime, "mark-2"))])
    );
    ticks(&mut runtime, 61);
    assert!(targets(&runtime, "walker-1").is_some());
    ticks(&mut runtime, 30);
    assert!(at(&runtime, "walker-1")[1] > 0.5);
}

#[test]
fn a_decision_it_cannot_take_changes_nothing() {
    let mut runtime = native("refused");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    let (one, two) = (
        number(entity(&runtime, "mark-1")),
        number(entity(&runtime, "mark-2")),
    );
    let me = number(entity(&runtime, "walker-1"));
    down(&mut runtime, "mark-2");
    let wrong: [&[(&str, f64)]; 7] = [
        // Whom it doesn't perceive, whom is dead, itself, no entity.
        &[("MindDecide", CHASE), ("MindTarget", one)],
        &[("MindDecide", CHASE), ("MindTarget", two)],
        &[("MindDecide", CHASE), ("MindTarget", me)],
        &[("MindDecide", CHASE), ("MindTarget", 0.5)],
        // A way outside -1 to 1, or a kind that isn't one.
        &[("MindDecide", WALK), ("MindWalkX", 1.5)],
        &[("MindDecide", 4.0)],
        &[("MindDecide", 1.5)],
    ];
    for actions in wrong {
        send(&mut runtime, 0, actions);
        ticks(&mut runtime, 1);
        assert_eq!(
            component(&runtime, "mind_decision", "walker-1"),
            None,
            "{actions:?}"
        );
        assert_eq!(component(&runtime, "mind_kept", "walker-1"), None);
    }
    assert_eq!(targets(&runtime, "walker-1"), Some(vec![two]));

    // Only its driver decides for it.
    send(&mut runtime, 1, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    // A driver that never sent anything, or that is no player, decides nothing.
    drive(&mut runtime, "walker-2", 2.0);
    drive(&mut runtime, "walker-1", 0.5);
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    assert_eq!(component(&runtime, "mind_decision", "walker-2"), None);
}

#[test]
fn a_decision_ends_when_its_target_or_unit_goes_down_or_nobody_drives() {
    let mut runtime = native("ends");
    drive(&mut runtime, "walker-1", 0.0);
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    let mark = number(entity(&runtime, "mark-1"));
    send(
        &mut runtime,
        0,
        &[("MindDecide", CHASE), ("MindTarget", mark)],
    );
    ticks(&mut runtime, 10);
    down(&mut runtime, "mark-1");
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    assert_eq!(
        targets(&runtime, "walker-1"),
        Some(numbers(&runtime, &["mark-1", "mark-2"]))
    );

    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 10);
    let who = entity(&runtime, "walker-1");
    runtime
        .world_mut()
        .part_mut::<Table>("mind_driver")
        .despawn(who);
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    assert!(targets(&runtime, "walker-1").is_some());

    drive(&mut runtime, "walker-1", 0.0);
    send(&mut runtime, 0, &[("MindDecide", STAND)]);
    ticks(&mut runtime, 10);
    down(&mut runtime, "walker-1");
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
}

#[test]
fn a_line_shows_for_four_seconds_and_a_hush_ends_it() {
    let mut runtime = native("says");
    drive(&mut runtime, "walker-1", 0.0);
    send(&mut runtime, 0, &[("MindSay", 3.0)]);
    ticks(&mut runtime, 1);
    assert_eq!(
        component(&runtime, "mind_says", "walker-1"),
        Some(vec![3.0, 240.0])
    );
    // Words change nothing else.
    assert_eq!(component(&runtime, "mind_decision", "walker-1"), None);
    ticks(&mut runtime, 239);
    assert_eq!(
        component(&runtime, "mind_says", "walker-1"),
        Some(vec![3.0, 1.0])
    );
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_says", "walker-1"), None);

    send(&mut runtime, 0, &[("MindSay", 2.0)]);
    ticks(&mut runtime, 1);
    // Not a line: the one that shows stays.
    send(&mut runtime, 0, &[("MindSay", 2.5)]);
    ticks(&mut runtime, 1);
    assert_eq!(
        component(&runtime, "mind_says", "walker-1"),
        Some(vec![2.0, 239.0])
    );
    send(&mut runtime, 0, &[("MindSay", -1.0)]);
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "mind_says", "walker-1"), None);
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("minds", &["Mind"], "minds-agree-cook");
    let play = |mut runtime: Runtime| {
        drive(&mut runtime, "walker-1", 0.0);
        drive(&mut runtime, "walker-2", 1.0);
        perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
        let mark = number(entity(&runtime, "mark-1"));
        (0..240)
            .map(|tick| {
                if tick % 50 == 0 {
                    send(
                        &mut runtime,
                        0,
                        &[("MindDecide", CHASE), ("MindTarget", mark)],
                    );
                    send(
                        &mut runtime,
                        1,
                        &[("MindDecide", WALK), ("MindWalkX", -0.5), ("MindSay", 1.0)],
                    );
                }
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("minds-agree-native"));
    let wasm = play(start_with("minds", wasm, "minds-agree-wasm"));
    assert_eq!(native, wasm);
}
