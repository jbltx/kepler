//! The rounds block in the testbed: a hero in a warm region against two foes. The test writes
//! `rounds_team`, `rounds_lives` and `rounds_spawn` itself, as a game would, and wounds units with
//! an effect.

mod support;

use std::collections::BTreeMap;

use kepler_physics::Physics;
use kepler_replay::Game;
use kepler_runtime::{Actions, Runtime};
use kepler_script::Table;
use kepler_ugas::{
    AttributeId, CueKind, EffectId, EffectSpec, Event, EventKind, Events, TagId, apply_from_world,
};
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

/// A round that team 1 wins: both foes fall.
fn foes_fall(runtime: &mut Runtime) {
    fell(runtime, "foe-1");
    fell(runtime, "foe-2");
    ticks(runtime, 1);
}

/// Restarts, and lets go of the key again.
fn next_round(runtime: &mut Runtime) {
    restart(runtime);
    ticks(runtime, 1);
    let values = BTreeMap::new();
    runtime.input(&Actions { player: 0, values }).unwrap();
}

#[test]
fn without_a_match_or_a_pause_the_block_counts_nothing_and_waits() {
    let mut runtime = native("rounds-no-match");
    teams(&mut runtime);
    foes_fall(&mut runtime);
    ticks(&mut runtime, 600);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    next_round(&mut runtime);
    for name in ["rounds_score", "rounds_next"] {
        assert_eq!(runtime.values(name), Some(vec![]), "{name}");
    }
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(component(&runtime, "rounds_match_result", who), None);
        assert_eq!(attribute(&runtime, who, "RoundsWon"), 0.0);
        assert_eq!(attribute(&runtime, who, "RoundsLost"), 0.0);
    }
}

#[test]
fn a_match_counts_the_won_rounds_and_ends_once_a_team_has_enough() {
    let mut runtime = native("rounds-match");
    teams(&mut runtime);
    // On any entity: the game says it once.
    set(&mut runtime, "rounds_match", "foe-2", &[2.0]);
    foes_fall(&mut runtime);
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 1.0, 2.0, 0.0])
    );
    assert_eq!(attribute(&runtime, "hero", "RoundsWon"), 1.0);
    assert_eq!(attribute(&runtime, "foe-1", "RoundsLost"), 1.0);
    assert_eq!(tags(&runtime, "hero", "Match.Won"), 0);
    next_round(&mut runtime);
    fell(&mut runtime, "hero");
    ticks(&mut runtime, 1);
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 1.0, 2.0, 1.0])
    );
    assert_eq!(attribute(&runtime, "hero", "RoundsLost"), 1.0);
    assert_eq!(attribute(&runtime, "foe-2", "RoundsWon"), 1.0);
    next_round(&mut runtime);
    assert_eq!(runtime.values("rounds_clock"), Some(vec![3.0, 0.0]));
    foes_fall(&mut runtime);
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 2.0, 2.0, 1.0])
    );
    assert_eq!(tags(&runtime, "hero", "Match.Won"), 1);
    assert_eq!(tags(&runtime, "hero", "Match.Lost"), 0);
    for foe in ["foe-1", "foe-2"] {
        assert_eq!(tags(&runtime, foe, "Match.Lost"), 1, "{foe}");
        assert_eq!(attribute(&runtime, foe, "RoundsLost"), 2.0, "{foe}");
    }
    assert!(component(&runtime, "rounds_match_result", "hero").unwrap()[0] > 0.0);

    // The next match starts from zero, at round 1.
    next_round(&mut runtime);
    assert_eq!(runtime.values("rounds_score"), Some(vec![]));
    assert_eq!(runtime.values("rounds_clock"), Some(vec![1.0, 0.0]));
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(tags(&runtime, who, "Match.Won"), 0, "{who}");
        assert_eq!(tags(&runtime, who, "Match.Lost"), 0, "{who}");
        assert_eq!(attribute(&runtime, who, "RoundsWon"), 0.0, "{who}");
        assert_eq!(attribute(&runtime, who, "RoundsLost"), 0.0, "{who}");
        assert_eq!(component(&runtime, "rounds_match_result", who), None);
    }
    foes_fall(&mut runtime);
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 1.0, 2.0, 0.0])
    );
    assert_eq!(tags(&runtime, "hero", "Match.Won"), 0);
}

fn counts(runtime: &Runtime, who: &str) -> [f64; 2] {
    [
        attribute(runtime, who, "RoundsWon"),
        attribute(runtime, who, "RoundsLost"),
    ]
}

/// Rounds that a pause alone carried on belong to no match.
#[test]
fn a_match_that_starts_later_counts_no_round_before_it() {
    let mut runtime = native("rounds-match-later");
    set(&mut runtime, "rounds_team", "hero", &[1.0]);
    set(&mut runtime, "rounds_team", "foe-1", &[2.0]);
    set(&mut runtime, "rounds_pause", "hero", &[2.0]);
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-1"), [0.0, 0.0]);
    next_round(&mut runtime);
    set(&mut runtime, "rounds_match", "hero", &[3.0]);
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-1"), [0.0, 0.0]);
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "hero"), [1.0, 0.0]);
    assert_eq!(counts(&runtime, "foe-1"), [0.0, 1.0]);
}

#[test]
fn each_unit_shows_the_counts_of_its_team_also_one_that_came_in_or_changed_teams() {
    let mut runtime = native("rounds-match-join");
    set(&mut runtime, "rounds_team", "hero", &[1.0]);
    set(&mut runtime, "rounds_team", "foe-1", &[2.0]);
    set(&mut runtime, "rounds_match", "hero", &[3.0]);
    fell(&mut runtime, "foe-1");
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "hero"), [1.0, 0.0]);
    assert_eq!(counts(&runtime, "foe-1"), [0.0, 1.0]);
    next_round(&mut runtime);

    // foe-2 comes in on the hero's team between two rounds, and shows its won round.
    set(&mut runtime, "rounds_team", "foe-2", &[1.0]);
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-2"), [1.0, 0.0]);
    fell(&mut runtime, "hero");
    fell(&mut runtime, "foe-2");
    ticks(&mut runtime, 1);
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 1.0, 2.0, 1.0])
    );
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(counts(&runtime, who), [1.0, 1.0], "{who}");
    }
    next_round(&mut runtime);

    // foe-1 goes over to team 3, which won nothing in two rounds, and back.
    set(&mut runtime, "rounds_team", "foe-1", &[3.0]);
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-1"), [0.0, 2.0]);
    set(&mut runtime, "rounds_team", "foe-1", &[2.0]);
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-1"), [1.0, 1.0]);
    // Onto the team that leads, and with it to the end of the match.
    set(&mut runtime, "rounds_team", "foe-1", &[1.0]);
    ticks(&mut runtime, 1);
    assert_eq!(counts(&runtime, "foe-1"), [1.0, 1.0]);
    set(&mut runtime, "rounds_team", "foe-2", &[2.0]);
    fell(&mut runtime, "foe-2");
    ticks(&mut runtime, 1);
    for who in ["hero", "foe-1"] {
        assert_eq!(counts(&runtime, who), [2.0, 1.0], "{who}");
    }
    assert_eq!(counts(&runtime, "foe-2"), [1.0, 2.0]);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

#[test]
fn a_draw_is_a_lost_round_for_every_team() {
    let mut runtime = native("rounds-match-draw");
    teams(&mut runtime);
    // Less than one won round is one.
    set(&mut runtime, "rounds_match", "hero", &[0.0]);
    for who in ["hero", "foe-1", "foe-2"] {
        fell(&mut runtime, who);
    }
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![0.0]));
    assert_eq!(
        runtime.values("rounds_score"),
        Some(vec![1.0, 0.0, 2.0, 0.0])
    );
    for who in ["hero", "foe-1", "foe-2"] {
        assert_eq!(attribute(&runtime, who, "RoundsLost"), 1.0, "{who}");
        assert_eq!(tags(&runtime, who, "Match.Lost"), 0, "{who}");
    }
    next_round(&mut runtime);
    foes_fall(&mut runtime);
    assert_eq!(tags(&runtime, "hero", "Match.Won"), 1);
}

#[test]
fn after_a_pause_the_next_round_starts_by_itself() {
    let mut runtime = native("rounds-pause");
    teams(&mut runtime);
    set(&mut runtime, "rounds_pause", "hero", &[30.0]);
    ticks(&mut runtime, 4);
    foes_fall(&mut runtime);
    assert_eq!(runtime.values("rounds_next"), Some(vec![35.0]));
    ticks(&mut runtime, 29);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    ticks(&mut runtime, 1);
    assert_eq!(outcome(&runtime), Some(vec![]));
    assert_eq!(runtime.values("rounds_clock"), Some(vec![2.0, 0.0]));
    assert_eq!(runtime.values("rounds_next"), Some(vec![]));
    assert_eq!(tags(&runtime, "foe-1", "State.Dead"), 0);

    // A restart before the end of the pause starts the round all the same, and a pause of less
    // than one tick is one.
    set(&mut runtime, "rounds_pause", "hero", &[-5.0]);
    foes_fall(&mut runtime);
    assert_eq!(runtime.values("rounds_next"), Some(vec![2.0]));
    next_round(&mut runtime);
    assert_eq!(runtime.values("rounds_clock"), Some(vec![3.0, 0.0]));
    assert_eq!(runtime.values("rounds_next"), Some(vec![]));
}

/// The cue events of the last tick.
fn cues(runtime: &Runtime) -> Vec<Event> {
    let events = runtime.world().resource::<Events>();
    (events.as_slice().iter())
        .filter(|e| matches!(e.kind, EventKind::Cue { .. }))
        .copied()
        .collect()
}

/// Who told which cue, and how.
fn told(runtime: &Runtime, events: &[Event]) -> Vec<(String, String, CueKind)> {
    let names = ["hero", "foe-1", "foe-2"];
    let name = |e: &Event| names.into_iter().find(|n| entity(runtime, n) == e.target);
    let tag = |id| {
        ["GameplayCue.Round.Won", "GameplayCue.Round.Lost"]
            .into_iter()
            .find(|t| TagId::of(t) == id)
    };
    (events.iter())
        .map(|e| {
            let EventKind::Cue { kind, tag: id } = e.kind else {
                unreachable!()
            };
            let who = name(e).unwrap_or("?").to_owned();
            (who, tag(id).unwrap_or("?").to_owned(), kind)
        })
        .collect()
}

/// Ticks, and gives the new cue events of each tick, as a presenter hears them: an event that a
/// system sends after UGAS's tick stays into the next tick, and the presenter drops what it had.
fn ticks_with_cues(runtime: &mut Runtime, ticks: u32) -> Vec<Event> {
    let mut all = vec![];
    let mut had = cues(runtime);
    for _ in 0..ticks {
        runtime.tick().unwrap();
        let now = cues(runtime);
        all.extend(now.iter().filter(|e| !had.contains(e)));
        had = now;
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    all
}

fn told_end(who: &str, tag: &str) -> (String, String, CueKind) {
    (who.to_owned(), tag.to_owned(), CueKind::Execute)
}

#[test]
fn a_unit_with_rounds_cue_tells_its_end_once_per_round() {
    let mut runtime = native("rounds-cue");
    teams(&mut runtime);
    set(&mut runtime, "rounds_cue", "hero", &[1.0]);
    set(&mut runtime, "rounds_cue", "foe-1", &[1.0]);
    set(&mut runtime, "rounds_cue", "foe-2", &[0.0]);
    fell(&mut runtime, "foe-1");
    assert_eq!(ticks_with_cues(&mut runtime, 3), []);
    fell(&mut runtime, "foe-2");
    let end = ticks_with_cues(&mut runtime, 1);
    assert_eq!(
        told(&runtime, &end),
        [
            told_end("hero", "GameplayCue.Round.Won"),
            told_end("foe-1", "GameplayCue.Round.Lost"),
        ]
    );
    // Over: nothing more, and the restart tells nothing.
    assert_eq!(ticks_with_cues(&mut runtime, DELAY), []);
    restart(&mut runtime);
    assert_eq!(ticks_with_cues(&mut runtime, 1), []);
    assert_eq!(outcome(&runtime), Some(vec![]));
    // The next round tells its own end, once.
    let values = BTreeMap::new();
    runtime.input(&Actions { player: 0, values }).unwrap();
    fell(&mut runtime, "hero");
    let end = ticks_with_cues(&mut runtime, 10);
    assert_eq!(
        told(&runtime, &end),
        [
            told_end("hero", "GameplayCue.Round.Lost"),
            told_end("foe-1", "GameplayCue.Round.Won"),
        ]
    );
}

#[test]
fn a_round_end_is_told_once_across_a_snapshot_and_ticks_run_again() {
    let mut runtime = native("rounds-cue-again");
    teams(&mut runtime);
    set(&mut runtime, "rounds_cue", "hero", &[1.0]);
    ticks(&mut runtime, 2);
    let before = runtime.world().save().unwrap();
    fell(&mut runtime, "foe-1");
    fell(&mut runtime, "foe-2");
    let first = ticks_with_cues(&mut runtime, 30);
    assert_eq!(
        told(&runtime, &first),
        [told_end("hero", "GameplayCue.Round.Won")]
    );
    let after = runtime.world().save().unwrap();

    // Run again from before the end, as a client that corrects its prediction: the end tick tells
    // the same event, which a presenter that had it drops, and no other.
    runtime.world_mut().load(&before).unwrap();
    fell(&mut runtime, "foe-1");
    fell(&mut runtime, "foe-2");
    assert_eq!(ticks_with_cues(&mut runtime, 30), first);

    // From a snapshot after the end, the round stays over and tells nothing.
    runtime.world_mut().load(&after).unwrap();
    assert_eq!(ticks_with_cues(&mut runtime, DELAY), []);
    assert_eq!(outcome(&runtime), Some(vec![1.0, 1.0]));
    let mut fresh = native("rounds-cue-loaded");
    fresh.world_mut().load(&after).unwrap();
    assert_eq!(ticks_with_cues(&mut fresh, DELAY), []);
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let wasm = cooked("rounds", &["Match", "Rounds"], "rounds-agree-cook");
    let play = |mut runtime: Runtime| {
        teams(&mut runtime);
        set(&mut runtime, "rounds_lives", "hero", &[2.0]);
        set(&mut runtime, "rounds_spawn", "hero", &HOME);
        set(&mut runtime, "rounds_cue", "hero", &[1.0]);
        set(&mut runtime, "rounds_match", "hero", &[2.0]);
        set(&mut runtime, "rounds_pause", "hero", &[30.0]);
        (0..600)
            .map(|tick| {
                match tick {
                    10 => fell(&mut runtime, "hero"),
                    300 => fell(&mut runtime, "foe-1"),
                    310 => fell(&mut runtime, "foe-2"),
                    400 => restart(&mut runtime),
                    450 => fell(&mut runtime, "foe-1"),
                    460 => fell(&mut runtime, "foe-2"),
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
