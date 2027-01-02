//! A match of rounds. Each unit is on a team. A unit whose `Health` reaches 0 goes down: it gets
//! `KnockedOutEffect`, and so `State.Dead`, and leaves every region. It loses a life, and stands up
//! again after `StandUpDelay` while it has lives left. A round ends once one team or none has a
//! unit that stands or will stand up again: the units of that team get `RoundWonEffect`, the others
//! `RoundLostEffect`. A unit with `rounds_cue` also tells its end as a gameplay cue, once. Then a
//! player's `RoundsRestart` starts the next round, or [`Match`](crate::matches::Match) after a
//! pause.
//!
//! All of it is in the world: the clock of the round, who is down until when, and the handle of
//! each effect that the block applied.

use kepler_sdk::prelude::Vec;

use kepler_sdk::math;
use kepler_sdk::{Access, EffectHandle, Entity, Pose, System, Tick, component, resource};

/// `[team]`: any number. It makes the entity a unit of the round. Only read.
const TEAM: &str = "rounds_team";
/// `[x, y, z]`: where the unit's body stands up, and starts each round. Only read.
const SPAWN: &str = "rounds_spawn";
/// `[1]`: the unit tells the end of each round as a gameplay cue. `[0]` or none keeps it quiet.
/// Only read.
const CUE: &str = "rounds_cue";
/// `[lives]`: how often the unit can still go down. Without it, once.
pub(crate) const LIVES: &str = "rounds_lives";
/// `[lives]`: [`LIVES`] when the block first met the unit. Each round starts with it.
pub(crate) const START: &str = "rounds_start";
/// `[since, stands_at, handle]`: the tick of the round it went down at, the one it stands up at or
/// -1 if it stays down, and its instance of [`KNOCKED_OUT`] or 0.
pub(crate) const DOWN: &str = "rounds_down";
/// `[handle]`: the unit's instance of [`WON`] or [`LOST`], or 0, once the round is over.
pub(crate) const RESULT: &str = "rounds_result";
/// `[round, tick]`: which round it is, from 1, and the ticks since it started.
pub(crate) const CLOCK: &str = "rounds_clock";
/// `[1, team]` once `team` won, `[0]` once none did, and empty while the round goes on. A count
/// first, so that every number can be a team.
pub(crate) const OUTCOME: &str = "rounds_outcome";

const HEALTH: &str = "Health";
const DELAY: &str = "StandUpDelay";
const KNOCKED_OUT: &str = "KnockedOutEffect";
const STAND_UP: &str = "StandUpEffect";
const WON: &str = "RoundWonEffect";
const LOST: &str = "RoundLostEffect";
const WON_CUE: &str = "RoundWonCueEffect";
const LOST_CUE: &str = "RoundLostCueEffect";
const RESTART: &str = "RoundsRestart";

/// Ticks in a second: the runtime ticks 60 times a second.
const RATE: f64 = 60.0;
/// The longest stand-up delay, in seconds: an hour.
const LONGEST: f64 = 3600.0;
/// Where [`DOWN`] says that a unit stays down.
const FOR_GOOD: f64 = -1.0;

pub struct Rounds;

impl System for Rounds {
    const READS: &'static [Access] = &[component(TEAM), component(SPAWN), component(CUE)];
    const WRITES: &'static [Access] = &[
        component(LIVES),
        component(START),
        component(DOWN),
        component(RESULT),
        resource(CLOCK),
        resource(OUTCOME),
    ];

    fn run(tick: &mut Tick) {
        let clock = tick.resource(CLOCK);
        let round = clock.first().copied().unwrap_or(1.0);
        let now = clock.get(1).copied().unwrap_or(0.0) + 1.0;
        tick.set_resource(CLOCK, &[round, now]);
        let units = tick.entities(TEAM);
        for &unit in &units {
            if tick.get(START, unit).is_none() {
                let lives = lives(tick, unit);
                tick.set(START, unit, &[lives]);
            }
        }
        let is_over = !tick.resource(OUTCOME).is_empty();
        if is_over {
            if wants_restart(tick) {
                restart(tick, &units, round + 1.0);
            }
            return;
        }
        for &unit in &units {
            stand_up_if_due(tick, unit, now);
        }
        for &unit in &units {
            if tick.get(DOWN, unit).is_none() && tick.attribute(unit, HEALTH) <= 0.0 {
                knock_out(tick, unit, now);
            }
        }
        end_if_decided(tick, &units);
    }
}

/// How often a unit can still go down. A number that isn't a whole one counts as its floor.
fn lives(tick: &Tick, unit: Entity) -> f64 {
    let lives = tick.get(LIVES, unit).and_then(|l| l.first().copied());
    math::max(math::floor(lives.unwrap_or(1.0)), 0.0)
}

/// Takes the unit out of play: the effect, no region, one life less, and when it stands up.
fn knock_out(tick: &mut Tick, unit: Entity, now: f64) {
    // An effect that a rule refuses leaves the unit down all the same, without the tag.
    let handle = tick.apply_effect(unit, KNOCKED_OUT).map_or(0.0, number);
    tick.keep_out_of_regions(unit, true);
    tick.leave_regions(unit);
    let left = math::max(lives(tick, unit) - 1.0, 0.0);
    tick.set(LIVES, unit, &[left]);
    let stands_at = if left > 0.0 {
        let seconds = math::clamp(tick.attribute(unit, DELAY), 0.0, LONGEST);
        now + math::max(math::ceil(seconds * RATE), 1.0)
    } else {
        FOR_GOOD
    };
    tick.set(DOWN, unit, &[now, stands_at, handle]);
}

fn stand_up_if_due(tick: &mut Tick, unit: Entity, now: f64) {
    let Some(down) = tick.get(DOWN, unit) else {
        return;
    };
    let stands_at = down.get(1).copied().unwrap_or(FOR_GOOD);
    if stands_at != FOR_GOOD && stands_at <= now {
        stand_up(tick, unit, &down);
    }
}

/// Puts a down unit back into play, at its spawn if it has one, with what `StandUpEffect` gives.
fn stand_up(tick: &mut Tick, unit: Entity, down: &[f64]) {
    if let Some(handle) = down.get(2).copied().and_then(whole).filter(|h| *h != 0) {
        tick.remove_effect_by_handle(unit, handle);
    }
    tick.remove(DOWN, unit);
    tick.keep_out_of_regions(unit, false);
    refresh(tick, unit);
}

/// `StandUpEffect`, and the body at the spawn, without linear velocity. The SDK can't set a spin,
/// so a body keeps the one it had. Without a spawn the body keeps its pose and velocity.
fn refresh(tick: &mut Tick, unit: Entity) {
    let _ = tick.apply_effect(unit, STAND_UP);
    let spawn = tick.get(SPAWN, unit).unwrap_or_default();
    if let [x, y, z] = spawn[..] {
        tick.set_pose(
            unit,
            Pose {
                position: [x, y, z],
                rotation: [0.0, 0.0, 0.0, 1.0],
            },
        );
        tick.set_velocity(unit, [0.0; 3]);
    }
}

/// Ends the round once one team or none has a unit in play. A round of one team never ends.
fn end_if_decided(tick: &mut Tick, units: &[Entity]) {
    let mut teams = Vec::new();
    let mut left = Vec::new();
    for &unit in units {
        let Some(team) = team(tick, unit) else {
            continue;
        };
        if !teams.contains(&team) {
            teams.push(team);
        }
        let is_out = tick
            .get(DOWN, unit)
            .is_some_and(|d| d.get(1).copied() == Some(FOR_GOOD));
        if !is_out && !left.contains(&team) {
            left.push(team);
        }
    }
    if teams.len() < 2 || left.len() > 1 {
        return;
    }
    let winner = left.first().copied();
    match winner {
        Some(team) => tick.set_resource(OUTCOME, &[1.0, team]),
        None => tick.set_resource(OUTCOME, &[0.0]),
    }
    for &unit in units {
        let Some(team) = team(tick, unit) else {
            continue;
        };
        let (effect, cue) = if Some(team) == winner {
            (WON, WON_CUE)
        } else {
            (LOST, LOST_CUE)
        };
        // A rule can refuse it, such as with a tag that blocks it. The round is over all the same.
        let handle = tick.apply_effect(unit, effect).map_or(0.0, number);
        tick.set(RESULT, unit, &[handle]);
        // Instant, so that its cue is told once, in this tick: the outcome that stays in the world
        // keeps the block from ending the round again.
        if tells_cue(tick, unit) {
            let _ = tick.apply_effect(unit, cue);
        }
    }
}

/// Whether the game wants the unit's end of a round heard.
fn tells_cue(tick: &Tick, unit: Entity) -> bool {
    tick.get(CUE, unit)
        .and_then(|c| c.first().copied())
        .is_some_and(|c| c != 0.0)
}

pub(crate) fn team(tick: &Tick, unit: Entity) -> Option<f64> {
    tick.get(TEAM, unit)?.first().copied()
}

/// Whether a player asks for the next round.
fn wants_restart(tick: &Tick) -> bool {
    (0..tick.players()).any(|player| tick.action(player, RESTART) >= 1.0)
}

/// Starts round `round`: every unit is in play again, with the lives it first had.
pub(crate) fn restart(tick: &mut Tick, units: &[Entity], round: f64) {
    for unit in tick.entities(RESULT) {
        let handle = tick.get(RESULT, unit).and_then(|r| r.first().copied());
        if let Some(handle) = handle.and_then(whole).filter(|h| *h != 0) {
            tick.remove_effect_by_handle(unit, handle);
        }
        tick.remove(RESULT, unit);
    }
    for unit in tick.entities(DOWN) {
        let down = tick.get(DOWN, unit).unwrap_or_default();
        if let Some(handle) = down.get(2).copied().and_then(whole).filter(|h| *h != 0) {
            tick.remove_effect_by_handle(unit, handle);
        }
        tick.remove(DOWN, unit);
        tick.keep_out_of_regions(unit, false);
    }
    for &unit in units {
        let start = tick.get(START, unit).unwrap_or_default();
        tick.set(LIVES, unit, &start);
        refresh(tick, unit);
    }
    tick.set_resource(OUTCOME, &[]);
    tick.set_resource(CLOCK, &[round, 0.0]);
}

/// A handle as a number of a component. Exact below 2^53, which holds every one.
pub(crate) fn number(value: EffectHandle) -> f64 {
    value as f64
}

/// The handle that a number of a component names, if it is a whole number that comes back as
/// itself.
pub(crate) fn whole(value: f64) -> Option<EffectHandle> {
    let whole = value as u64;
    (value >= 0.0 && number(whole) == value).then_some(whole)
}
