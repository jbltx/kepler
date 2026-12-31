//! Playtests: scripts of pads to hold, with steps that say what the game must give then.
//!
//! ```json
//! { "steps": [
//!   { "hold": [["right"], []], "ticks": 30 },
//!   { "expect": 0, "x_at_least": -400, "action": "Walk" },
//!   { "round": 1, "winner": null }
//! ] }
//! ```
//!
//! `hold` gives the buttons of player 0, then of player 1, for `ticks` ticks. `expect` names a
//! fighter and what it must have. A step with `round`, `winner` or `rounds` checks the match.

use crate::{Action, Duel, Fighter, Pad, Rules, State};
use kepler_replay::Game;
use kepler_rollback::Pads;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Script {
    steps: Vec<Step>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Step {
    Hold(Hold),
    Expect(Expect),
    Match(Match),
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Hold {
    hold: [Vec<String>; 2],
    ticks: u32,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    expect: usize,
    health: Option<i32>,
    health_below: Option<i32>,
    wins: Option<u32>,
    airborne: Option<bool>,
    /// The name of the action: `Idle`, `Walk`, `Block`, `Attack` or `Stunned`.
    action: Option<String>,
    x_at_least: Option<i32>,
    x_at_most: Option<i32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Match {
    round: Option<u32>,
    /// `null` while nobody has won.
    #[serde(default, deserialize_with = "some")]
    winner: Option<Option<usize>>,
    /// Who won each round so far.
    rounds: Option<Vec<Option<usize>>>,
}

/// Keeps a `null` apart from a missing key.
fn some<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<usize>>, D::Error> {
    Option::<usize>::deserialize(d).map(Some)
}

fn pad(buttons: &[String]) -> Result<Pad, String> {
    let mut pad = Pad::default();
    for button in buttons {
        let slot = match button.as_str() {
            "left" => &mut pad.left,
            "right" => &mut pad.right,
            "jump" => &mut pad.jump,
            "light" => &mut pad.light,
            "heavy" => &mut pad.heavy,
            "block" => &mut pad.block,
            other => return Err(format!("no button {other:?}")),
        };
        *slot = true;
    }
    Ok(pad)
}

fn action_name(action: Action) -> &'static str {
    match action {
        Action::Idle => "Idle",
        Action::Walk => "Walk",
        Action::Block => "Block",
        Action::Attack { .. } => "Attack",
        Action::Stunned { .. } => "Stunned",
    }
}

fn check_fighter(e: &Expect, f: &Fighter) -> Vec<String> {
    let mut wrong = vec![];
    let mut want = |ok: bool, what: String| {
        if !ok {
            wrong.push(what);
        }
    };
    if let Some(h) = e.health {
        want(f.health == h, format!("health {} is not {h}", f.health));
    }
    if let Some(h) = e.health_below {
        want(
            f.health < h,
            format!("health {} is not below {h}", f.health),
        );
    }
    if let Some(w) = e.wins {
        want(f.wins == w, format!("wins {} is not {w}", f.wins));
    }
    if let Some(a) = e.airborne {
        want(
            (f.y > 0) == a,
            format!("height {} is not airborne {a}", f.y),
        );
    }
    if let Some(a) = &e.action {
        let name = action_name(f.action);
        want(name == a, format!("action {name} is not {a}"));
    }
    if let Some(x) = e.x_at_least {
        want(f.x >= x, format!("x {} is below {x}", f.x));
    }
    if let Some(x) = e.x_at_most {
        want(f.x <= x, format!("x {} is above {x}", f.x));
    }
    wrong
}

fn check_match(m: &Match, s: &State) -> Vec<String> {
    let mut wrong = vec![];
    if let Some(r) = m.round
        && s.round != r
    {
        wrong.push(format!("round {} is not {r}", s.round));
    }
    if let Some(w) = m.winner
        && s.winner != w
    {
        wrong.push(format!("winner {:?} is not {w:?}", s.winner));
    }
    if let Some(r) = &m.rounds
        && &s.rounds != r
    {
        wrong.push(format!("rounds {:?} are not {r:?}", s.rounds));
    }
    wrong
}

/// Runs a playtest with these rules, and returns the game at its end.
///
/// # Errors
/// If the script can't be read, or names each step that didn't hold, with the tick.
pub fn run(rules: Rules, script: &str) -> Result<Duel, String> {
    let script: Script = serde_json::from_str(script).map_err(|e| e.to_string())?;
    let mut duel = Duel::new(rules);
    let mut wrong = vec![];
    for (n, step) in script.steps.iter().enumerate() {
        let state = duel.state();
        let found = match step {
            Step::Hold(h) => {
                let pads = [pad(&h.hold[0])?, pad(&h.hold[1])?];
                for _ in 0..h.ticks {
                    duel.pads(&pads);
                    duel.tick().map_err(|e| e.to_string())?;
                }
                vec![]
            }
            Step::Expect(e) => {
                let f = state
                    .fighters
                    .get(e.expect)
                    .ok_or_else(|| format!("step {n}: no fighter {}", e.expect))?;
                check_fighter(e, f)
            }
            Step::Match(m) => check_match(m, &state),
        };
        for what in found {
            wrong.push(format!("step {n}, tick {}: {what}", state.tick));
        }
    }
    if wrong.is_empty() {
        Ok(duel)
    } else {
        Err(wrong.join("\n"))
    }
}
