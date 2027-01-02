//! What a game may add to the rounds: a match, and a pause after which the next round starts by
//! itself. It runs right after [`Rounds`](crate::rounds::Rounds), and reads the end of each round
//! from `rounds_outcome`.
//!
//! With `rounds_match`, it counts the rounds that each team won. Once a team has won enough, its
//! units get `MatchWonEffect` and the others `MatchLostEffect`, and the next round starts a new
//! match, from round 1 and from zero. With `rounds_pause`, the next round starts that many ticks
//! after the end of one, as if a player had sent `RoundsRestart`.
//!
//! A system of its own, so that a game that wants neither has none of its parts in the world.

use kepler_sdk::prelude::Vec;

use kepler_sdk::math;
use kepler_sdk::{Access, Entity, System, Tick, component, resource};

use crate::rounds::{CLOCK, DOWN, LIVES, OUTCOME, RESULT, START, number, restart, team, whole};

/// `[wins]`: how many won rounds win a match. Only read, from the first entity that has it.
const MATCH: &str = "rounds_match";
/// `[ticks]`: how long after the end of a round the next one starts by itself. Only read, from the
/// first entity that has it.
const PAUSE: &str = "rounds_pause";
/// `[team, wins, team, wins, …]`: the rounds that each team won in this match, in the order of the
/// teams' numbers.
const SCORE: &str = "rounds_score";
/// `[round, played]`: the last round of [`CLOCK`] whose end the system took in, and how many rounds
/// of this match ended. Empty before the first.
const COUNTED: &str = "rounds_counted";
/// `[team, won, lost]`: the team and the counts that the unit's `RoundsWon` and `RoundsLost` show.
const SHOWN: &str = "rounds_shown";
/// `[tick]`: the tick of [`CLOCK`] at which the next round starts by itself, while a round is over.
const NEXT: &str = "rounds_next";
/// `[handle]`: the unit's instance of [`MATCH_WON`] or [`MATCH_LOST`], or 0, once the match is over.
const MATCH_RESULT: &str = "rounds_match_result";
/// What makes an entity a unit. Only read.
const TEAM: &str = "rounds_team";
/// Where a unit starts a round. Only read, by the restart.
const SPAWN: &str = "rounds_spawn";

const MATCH_WON: &str = "MatchWonEffect";
const MATCH_LOST: &str = "MatchLostEffect";
const COUNT_WON: &str = "RoundCountedWonEffect";
const COUNT_LOST: &str = "RoundCountedLostEffect";
const NEW_MATCH: &str = "NewMatchEffect";

/// The longest pause, in ticks: an hour at 60 ticks a second.
const LONGEST_PAUSE: f64 = 216_000.0;

pub struct Match;

impl System for Match {
    const READS: &'static [Access] = &[
        component(TEAM),
        component(SPAWN),
        component(MATCH),
        component(PAUSE),
    ];
    // What a restart writes too, as `Rounds` does.
    const WRITES: &'static [Access] = &[
        component(LIVES),
        component(START),
        component(DOWN),
        component(RESULT),
        component(MATCH_RESULT),
        component(SHOWN),
        resource(CLOCK),
        resource(OUTCOME),
        resource(SCORE),
        resource(COUNTED),
        resource(NEXT),
    ];

    fn run(tick: &mut Tick) {
        let wins = setting(tick, MATCH, f64::MAX);
        let clock = tick.resource(CLOCK);
        let round = clock.first().copied().unwrap_or(1.0);
        let now = clock.get(1).copied().unwrap_or(0.0);
        let units = tick.entities(TEAM);
        if !tick.resource(OUTCOME).is_empty() {
            let counted = tick.resource(COUNTED);
            if counted.first() != Some(&round) {
                let before = counted.get(1).copied().unwrap_or(0.0);
                // A round without a match counts for none that starts later.
                let played = if wins.is_some() { before + 1.0 } else { 0.0 };
                tick.set_resource(COUNTED, &[round, played]);
                if let Some(wins) = wins {
                    count(tick, &units, wins);
                }
                if let Some(pause) = setting(tick, PAUSE, LONGEST_PAUSE) {
                    tick.set_resource(NEXT, &[now + pause]);
                }
            }
            let next = tick.resource(NEXT).first().copied();
            if next.is_none_or(|next| now < next) {
                if wins.is_some() {
                    show(tick, &units);
                }
                return;
            }
            restart(tick, &units, round + 1.0);
        }
        // The round goes on, or just started.
        if !tick.resource(NEXT).is_empty() {
            tick.set_resource(NEXT, &[]);
        }
        if let Some(wins) = wins {
            if is_won(tick, wins) {
                new_match(tick);
            }
            show(tick, &units);
        }
    }
}

/// Brings `RoundsWon` and `RoundsLost` of each unit to what its team has in the match, also of a
/// unit that came in or changed teams since. The SDK can't apply an effect with a magnitude that
/// the system gives, so the counting effects go on as often as the unit is behind, and
/// `NewMatchEffect` starts it from 0 when it is ahead.
fn show(tick: &mut Tick, units: &[Entity]) {
    let mut score = tick.resource(SCORE);
    let played = tick.resource(COUNTED).get(1).copied().unwrap_or(0.0);
    for &unit in units {
        let Some(team) = team(tick, unit) else {
            continue;
        };
        let at = wins_of(&mut score, team);
        let won = score[at];
        let lost = played - won;
        let shown = tick.get(SHOWN, unit).unwrap_or_default();
        let (from_won, from_lost) = match shown[..] {
            [t, w, l] if t == team && w <= won && l <= lost => (w, l),
            [_, 0.0, 0.0] | [] => (0.0, 0.0),
            _ => {
                let _ = tick.apply_effect(unit, NEW_MATCH);
                (0.0, 0.0)
            }
        };
        if shown[..] == [team, won, lost] {
            continue;
        }
        for _ in 0..whole(won - from_won).unwrap_or(0) {
            let _ = tick.apply_effect(unit, COUNT_WON);
        }
        for _ in 0..whole(lost - from_lost).unwrap_or(0) {
            let _ = tick.apply_effect(unit, COUNT_LOST);
        }
        tick.set(SHOWN, unit, &[team, won, lost]);
    }
}

/// A setting of the game: the first number of `name` of the first entity that has it, as a whole
/// number from 1 to `most`. `None` if no entity has it.
fn setting(tick: &Tick, name: &str, most: f64) -> Option<f64> {
    let first = *tick.entities(name).first()?;
    let value = tick.get(name, first)?.first().copied().unwrap_or(1.0);
    Some(math::clamp(math::floor(value), 1.0, most))
}

/// Counts the end of the round into the match: a won round for the team of the outcome, if any,
/// and the end of the match once a team has `wins` won rounds.
fn count(tick: &mut Tick, units: &[Entity], wins: f64) {
    let winner = match tick.resource(OUTCOME)[..] {
        [1.0, team] => Some(team),
        _ => None,
    };
    let mut score = tick.resource(SCORE);
    for &unit in units {
        if let Some(team) = team(tick, unit) {
            wins_of(&mut score, team);
        }
    }
    let won = winner.map_or(0.0, |team| {
        let at = wins_of(&mut score, team);
        score[at] += 1.0;
        score[at]
    });
    tick.set_resource(SCORE, &score);
    let is_over = won >= wins;
    for &unit in units {
        let Some(team) = team(tick, unit) else {
            continue;
        };
        let is_winner = Some(team) == winner;
        if is_over {
            // A rule can refuse it. The match is over all the same.
            let effect = if is_winner { MATCH_WON } else { MATCH_LOST };
            let handle = tick.apply_effect(unit, effect).map_or(0.0, number);
            tick.set(MATCH_RESULT, unit, &[handle]);
        }
    }
}

/// Where the wins of `team` are in `score`, `[team, wins, …]` in the order of the teams' numbers.
/// A team that isn't there yet comes in with 0.
fn wins_of(score: &mut Vec<f64>, team: f64) -> usize {
    let mut at = 0;
    while at + 1 < score.len() && score[at] < team {
        at += 2;
    }
    if score.get(at) != Some(&team) {
        score.insert(at, 0.0);
        score.insert(at, team);
    }
    at + 1
}

/// Whether a team has won the match.
fn is_won(tick: &Tick, wins: f64) -> bool {
    let score = tick.resource(SCORE);
    score
        .chunks(2)
        .any(|pair| pair.get(1).is_some_and(|w| *w >= wins))
}

/// Starts the next match: without the effects of the last one and without a won round, at round 1.
/// [`show`] takes each unit's counts back to 0.
fn new_match(tick: &mut Tick) {
    for unit in tick.entities(MATCH_RESULT) {
        let handle = tick
            .get(MATCH_RESULT, unit)
            .and_then(|r| r.first().copied());
        if let Some(handle) = handle.and_then(whole).filter(|h| *h != 0) {
            tick.remove_effect_by_handle(unit, handle);
        }
        tick.remove(MATCH_RESULT, unit);
    }
    tick.set_resource(SCORE, &[]);
    tick.set_resource(COUNTED, &[]);
    let now = tick.resource(CLOCK).get(1).copied().unwrap_or(0.0);
    tick.set_resource(CLOCK, &[1.0, now]);
}
