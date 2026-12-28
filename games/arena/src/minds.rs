//! Characters that somebody outside the simulation drives, such as a language model through the hub.
//!
//! A decision comes as an [`Input::Decide`](crate::Input::Decide), so the journal of a replay has it
//! at its tick, and the replay needs nobody to decide again. A decision holds for [`DEADLINE`] ticks.
//! Without a newer one by then, the character does what its behavior does by itself. The deadline is
//! in ticks and never in seconds, so a slow answer changes when a decision comes, and the journal says
//! when.
//!
//! Only who has a behavior with `ChaseSpeed` takes decisions: it walks with that speed.
//! [`Arena::sight`](crate::Arena::sight) says what a character perceives: whom it saw when it last
//! looked, as for a goblin that decides by itself.

use kepler_ecs::{Entity, Resource};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many ticks a decision holds: two seconds.
pub const DEADLINE: u64 = 120;

/// What a driven character does, until the next decision or the [`DEADLINE`].
///
/// In JSON: `{"walk": [x, z]}`, `{"chase": "player-1"}` or `"stand"`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub enum Decision {
    /// Walks this way along the ground with its chase speed: X and Z of the world, each from -1 to
    /// 1. Longer than 1 walks as fast as 1.
    Walk([f32; 2]),
    /// Walks to somebody that it sees now, by name, and tries its attacks within reach, as a goblin
    /// does by itself. If that one goes down, the character does what it does by itself.
    Chase(String),
    /// Stands where it is.
    Stand,
}

/// A decision, with the entity in place of a name.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Order {
    Walk([f32; 2]),
    Chase(Entity),
    Stand,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Mind {
    pub order: Order,
    /// The first tick that it no longer holds.
    pub until: u64,
}

/// The decisions that hold, by character.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Minds(pub BTreeMap<Entity, Mind>);

impl Resource for Minds {
    const NAME: &str = "arena.minds";
}

/// What a character perceives, for whoever decides for it. Names and numbers come from the game's
/// documents.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Sight {
    /// The tick that runs next. A decision now comes before it.
    pub tick: u64,
    /// The character itself.
    pub me: Seen,
    /// Which way it looks, along the ground.
    pub facing: [f64; 3],
    /// Whom it saw when it last looked, in the order of the scene.
    pub sees: Vec<Seen>,
    /// The decision that holds, if one does.
    pub decision: Option<Decision>,
    /// The first tick that it no longer holds.
    pub until: Option<u64>,
}

/// Somebody, as a character sees it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    pub name: String,
    pub team: Option<String>,
    /// Of the feet.
    pub position: [f64; 3],
    pub health: Option<f64>,
}
