//! What a controller does by itself, such as a goblin that looks around.
//!
//! UGAS has no document for it, so arena reads the Base Values of a controller that no scene places:
//! `GoblinBehavior` for each placement of `Goblin`, and so on for any name. Each file `goblin_*` in
//! `entities/` is arena's own.

use kepler_content::{Game, Kind, Problem, Scene, Value};
use kepler_ugas::EffectId;
use kepler_ugas::content::AbilityGrant;
use std::collections::BTreeMap;

/// Of one controller. A change needs a new game: the state doesn't hold it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Behavior {
    /// Metres. Without `SightRange` it sees nothing.
    pub sight_range: Option<f64>,
    /// Degrees from straight ahead. 180 without `SightHalfAngle`.
    pub sight_half_angle: f64,
    /// Metres per second towards whom it sees. Without `ChaseSpeed` it stays.
    pub chase_speed: Option<f64>,
    /// Metres along the ground. It stops this near, from `Reach`, 1.5 without.
    pub reach: f64,
    /// The abilities of the behavior's controller. Arena grants them, and tries them on whom it
    /// chases once that one is within reach.
    pub attacks: Vec<AbilityGrant>,
}

/// For the whole game.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Behaviors {
    /// For each placement, if its controller has one.
    pub of: Vec<Option<Behavior>>,
    /// The effect that grants `State.Perceiving`. Without it, nobody becomes aware.
    pub perceiving: Option<EffectId>,
    /// The document of that effect. A run that goes on holds effects made from it.
    pub perceiving_document: Option<Value>,
}

/// Larger ones would ask the physics for more than it answers.
const LONGEST_SIGHT: f64 = 1000.0;
/// In m/s, far below what the physics takes, and faster than any goblin needs.
const FASTEST_CHASE: f64 = 100.0;

impl Behaviors {
    pub fn read(game: &Game, scene: &Scene, problems: &mut Vec<Problem>) -> Self {
        let controllers = &game.definitions.controllers;
        let mut read = |controller: &str| {
            let name = format!("{controller}Behavior");
            let found = controllers.iter().find(|c| c.name == name)?;
            let attributes = found.attribute_sets.iter().flat_map(|s| &s.attributes);
            let mut behavior = Behavior {
                sight_range: None,
                sight_half_angle: 180.0,
                chase_speed: None,
                reach: 1.5,
                attacks: found.abilities.clone(),
            };
            for attribute in attributes {
                let value = attribute.base;
                let (slot, most) = match &attribute.name[..] {
                    "SightRange" => (behavior.sight_range.insert(0.0), LONGEST_SIGHT),
                    "SightHalfAngle" => (&mut behavior.sight_half_angle, 180.0),
                    "ChaseSpeed" => (behavior.chase_speed.insert(0.0), FASTEST_CHASE),
                    "Reach" => (&mut behavior.reach, LONGEST_SIGHT),
                    _ => continue,
                };
                if (0.0..=most).contains(&value) {
                    *slot = value;
                } else {
                    problems.push(whole_game(format!(
                        "`{}` of the controller {name} is {value}, not from 0 to {most}",
                        attribute.name
                    )));
                }
            }
            Some(behavior)
        };
        // Each controller once, so each problem is told once.
        let mut read_once = BTreeMap::new();
        let of = scene.placements.iter().map(|p| {
            let controller = &p.controller[..];
            let behavior = read_once
                .entry(controller)
                .or_insert_with(|| read(controller));
            behavior.clone()
        });
        let of = of.collect();
        let perceiving = granting(game, "State.Perceiving", problems);
        let documents = game.documents.iter();
        let mut effects = documents.filter(|d| d.kind == Kind::GameplayEffect);
        let perceiving_document = perceiving.and_then(|id| {
            let found = effects.find(|d| d.name().map(EffectId::of) == Some(id))?;
            Some(found.value.clone())
        });
        Self {
            of,
            perceiving,
            perceiving_document,
        }
    }
}

fn whole_game(message: String) -> Problem {
    Problem {
        source: "the whole game".into(),
        document: 0,
        path: String::new(),
        rule: "unsupported",
        message,
    }
}

/// The one effect that grants a tag. Two would leave arena to guess.
fn granting(game: &Game, tag: &str, problems: &mut Vec<Problem>) -> Option<EffectId> {
    let effects = game.definitions.effects.iter();
    let found: Vec<_> = effects
        .filter(|e| e.granted_tags.iter().any(|t| t.name() == tag))
        .map(|e| &e.name[..])
        .collect();
    match found[..] {
        [] => None,
        [name] => Some(EffectId::of(name)),
        _ => {
            problems.push(whole_game(format!(
                "arena applies the one effect that grants `{tag}`, and {} do",
                found.join(", ")
            )));
            None
        }
    }
}
