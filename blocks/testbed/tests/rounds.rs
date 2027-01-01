//! The rounds block in the testbed: a hero in a warm region against two foes. The test writes
//! `rounds_team`, `rounds_lives` and `rounds_spawn` itself, as a game would, and wounds units with
//! an effect.

mod support;

use std::collections::BTreeMap;

use kepler_physics::Physics;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use kepler_ugas::{AttributeId, EffectId, EffectSpec, TagId, apply_from_world};
use support::{component, cooked, entity, native, start_with};

/// The default `StandUpDelay`, in ticks.
const DELAY: u32 = 180;
/// Where the hero starts, in its region.
const HOME: [f64; 3] = [-20.0, 0.4, 0.0];

fn set(runtime: &mut Runtime, name: &str, who: &str, value: &[f64]) {
    let who = entity(runtime, who);
    runtime
        .world_mut()
        .part_mut::<Table>(name)
        .insert(who, value.to_vec());
}

/// The hero on team 1, the foes on team 2.
fn teams(runtime: &mut Runtime) {
    set(runtime, "rounds_team", "hero", &[1.0]);
    set(runtime, "rounds_team", "foe-1", &[2.0]);
    set(runtime, "rounds_team", "foe-2", &[2.0]);
}

fn ticks(runtime: &mut Runtime, ticks: u32) {
    for _ in 0..ticks {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

/// 60 Health less.
fn wound(runtime: &mut Runtime, who: &str) {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of("Wound"));
    apply_from_world(runtime.world_mut(), who, spec).unwrap();
}

/// From 100 Health to below 0.
fn fell(runtime: &mut Runtime, who: &str) {
    wound(runtime, who);
    wound(runtime, who);
}

fn attribute(runtime: &Runtime, who: &str, name: &str) -> f64 {
    let who = entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.current(AttributeId::of(name)).unwrap()
}

fn tags(runtime: &Runtime, who: &str, tag: &str) -> usize {
    let who = entity(runtime, who);
    let view = kepler_ugas::view(runtime.world(), who).unwrap();
    view.all_tag_count(TagId::of(tag))
}

fn outcome(runtime: &Runtime) -> Option<Vec<f64>> {
    runtime.values("rounds_outcome")
}

fn restart(runtime: &mut Runtime) {
    let values = BTreeMap::from([("RoundsRestart".to_owned(), 1.0)]);
    runtime.input(&Actions { player: 0, values }).unwrap();
}

fn place(runtime: &mut Runtime, who: &str, x: f32) {
    let who = entity(runtime, who);
    let mut physics = runtime.world_mut().part_mut::<Physics>(Physics::NAME);
    let mut at = physics.transform(who).unwrap();
    at.position.x = x;
    physics.set_transform(who, at).unwrap();
}

fn x(runtime: &Runtime, who: &str) -> f64 {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    f64::from(physics.transform(entity(runtime, who)).unwrap().position.x)
}

#[test]
fn a_unit_at_zero_health_goes_down_and_leaves_its_regions() {
    let mut runtime = native("rounds-down");
    teams(&mut runtime);
    ticks(&mut runtime, 1);
    // Warm in its region.
    assert_eq!(attribute(&runtime, "hero", "Size"), 2.0);
    wound(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "rounds_down", "hero"), None);
    wound(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    let down = component(&runtime, "rounds_down", "hero").unwrap();
    // Down at the third tick, for good: one life by default.
    assert_eq!(down[..2], [3.0, -1.0]);
    assert_ne!(down[2], 0.0);
    assert_eq!(tags(&runtime, "hero", "State.Dead"), 1);
    assert_eq!(attribute(&runtime, "hero", "Size"), 1.0);
    assert_eq!(component(&runtime, "rounds_lives", "hero"), Some(vec![0.0]));
    // It stays out of the region where it lies.
    ticks(&mut runtime, 10);
    assert_eq!(attribute(&runtime, "hero", "Size"), 1.0);
}

#[test]
fn a_unit_with_lives_stands_up_at_its_spawn_after_the_delay() {
    let mut runtime = native("rounds-stand-up");
    teams(&mut runtime);
    set(&mut runtime, "rounds_lives", "hero", &[2.0]);
    set(&mut runtime, "rounds_spawn", "hero", &HOME);
    place(&mut runtime, "hero", -12.0);
    fell(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    assert_eq!(
        component(&runtime, "rounds_down", "hero").unwrap()[..2],
        [1.0, f64::from(1 + DELAY)]
    );
    ticks(&mut runtime, DELAY - 1);
    assert_eq!(tags(&runtime, "hero", "State.Dead"), 1);
    ticks(&mut runtime, 1);
    assert_eq!(component(&runtime, "rounds_down", "hero"), None);
    assert_eq!(tags(&runtime, "hero", "State.Dead"), 0);
    assert_eq!(attribute(&runtime, "hero", "Health"), 100.0);
    assert_eq!(component(&runtime, "rounds_lives", "hero"), Some(vec![1.0]));
    assert!((x(&runtime, "hero") - HOME[0]).abs() < 0.01);
    // Back in the region, at its next update.
    ticks(&mut runtime, 1);
    assert_eq!(attribute(&runtime, "hero", "Size"), 2.0);
    assert_eq!(outcome(&runtime), Some(vec![]));
}

#[test]
fn the_last_team_left_wins() {
    let mut runtime = native("rounds-won");
    teams(&mut runtime);
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
    fell(&mut runtime, "foe-2");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    assert_eq!(tags(&runtime, "hero", "Round.Won"), 1);
    assert_eq!(tags(&runtime, "hero", "Round.Lost"), 0);
    for foe in ["foe-1", "foe-2"] {
        assert_eq!(tags(&runtime, foe, "Round.Lost"), 1);
    }
    // Over: nothing changes it, and a unit that falls now isn't put down.
    fell(&mut runtime, "hero");
    ticks(&mut runtime, 5);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    assert_eq!(component(&runtime, "rounds_down", "hero"), None);
}

#[test]
fn nobody_wins_when_the_last_teams_go_out_together() {
    let mut runtime = native("rounds-draw");
    teams(&mut runtime);
    for who in ["hero", "foe-1", "foe-2"] {
        fell(&mut runtime, who);
    }
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![0.0]));
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(tags(&runtime, who, "Round.Lost"), 1);
    }
}

#[test]
fn a_win_of_team_minus_one_is_no_draw() {
    let mut runtime = native("rounds-minus-one");
    set(&mut runtime, "rounds_team", "hero", &[-1.0]);
    set(&mut runtime, "rounds_team", "foe-1", &[2.0]);
    set(&mut runtime, "rounds_team", "foe-2", &[2.0]);
    fell(&mut runtime, "foe-1");
    fell(&mut runtime, "foe-2");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![1.0, -1.0]));
    assert_eq!(tags(&runtime, "hero", "Round.Won"), 1);
}

#[test]
fn a_unit_that_will_stand_up_keeps_its_team_in_but_not_once_the_round_is_over() {
    let mut runtime = native("rounds-still-in");
    teams(&mut runtime);
    set(&mut runtime, "rounds_lives", "hero", &[2.0]);
    fell(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
    fell(&mut runtime, "foe-1");
    fell(&mut runtime, "foe-2");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    // Nobody stands up once the round is over.
    ticks(&mut runtime, DELAY);
    assert_eq!(tags(&runtime, "hero", "State.Dead"), 1);
}

#[test]
fn one_team_alone_never_ends_a_round() {
    let mut runtime = native("rounds-alone");
    set(&mut runtime, "rounds_team", "hero", &[1.0]);
    set(&mut runtime, "rounds_team", "foe-1", &[1.0]);
    fell(&mut runtime, "hero");
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(tags(&runtime, "hero", "State.Dead"), 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
}

#[test]
fn a_restart_starts_the_next_round_as_the_first_one_started() {
    let mut runtime = native("rounds-restart");
    teams(&mut runtime);
    set(&mut runtime, "rounds_lives", "foe-1", &[2.0]);
    set(&mut runtime, "rounds_spawn", "foe-1", &[-24.0, 0.4, 0.0]);
    // Asking while the round goes on does nothing.
    restart(&mut runtime);
    ticks(&mut runtime, 1);
    assert_eq!(runtime.values("rounds_clock"), Some(vec![1.0, 1.0]));
    fell(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 2.0]));
    assert_eq!(tags(&runtime, "foe-1", "Round.Won"), 1);
    place(&mut runtime, "foe-1", -30.0);
    restart(&mut runtime);
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
    assert_eq!(runtime.values("rounds_clock"), Some(vec![2.0, 0.0]));
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(tags(&runtime, who, "Round.Won"), 0, "{who}");
        assert_eq!(tags(&runtime, who, "Round.Lost"), 0, "{who}");
        assert_eq!(tags(&runtime, who, "State.Dead"), 0, "{who}");
        assert_eq!(attribute(&runtime, who, "Health"), 100.0, "{who}");
        assert_eq!(component(&runtime, "rounds_down", who), None, "{who}");
    }
    assert_eq!(component(&runtime, "rounds_lives", "hero"), Some(vec![1.0]));
    assert_eq!(
        component(&runtime, "rounds_lives", "foe-1"),
        Some(vec![2.0])
    );
    // Back at its spawn. Who has none stays where it is.
    assert!((x(&runtime, "foe-1") + 24.0).abs() < 0.01);
    // The hero is back in play, and in its region.
    ticks(&mut runtime, 1);
    assert_eq!(attribute(&runtime, "hero", "Size"), 2.0);
    let values = BTreeMap::new();
    runtime.input(&Actions { player: 0, values }).unwrap();
    fell(&mut runtime, "foe-2");
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("rounds", &["Rounds"], "rounds-agree-cook");
    let play = |mut runtime: Runtime| {
        teams(&mut runtime);
        set(&mut runtime, "rounds_lives", "hero", &[2.0]);
        set(&mut runtime, "rounds_spawn", "hero", &HOME);
        (0..600)
            .map(|tick| {
                match tick {
                    10 => fell(&mut runtime, "hero"),
                    300 => fell(&mut runtime, "foe-1"),
                    310 => fell(&mut runtime, "foe-2"),
                    400 => restart(&mut runtime),
                    _ => {}
                }
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("rounds-agree-native"));
    let wasm = play(start_with("rounds", wasm, "rounds-agree-wasm"));
    assert_eq!(native, wasm);
}
