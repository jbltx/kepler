//! What a replay file holds: enough to run a game again and get the same state at every tick.
//!
//! These types are also written without field names. A new, removed or reordered field needs a new
//! [`FORMAT`].

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{ContentHash, Finite, InputValue, Seed, StateHash};

/// The version of the types in this module.
pub const FORMAT: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub header: Header,
    /// In the order it happened. Ticks never go down.
    pub journal: Vec<Entry>,
    /// The first one is where the run starts, unless it starts from the content alone.
    pub snapshots: Vec<Snapshot>,
    /// The hash after each tick, from the first tick of the run.
    pub hashes: Vec<StateHash>,
}

/// What must match before a replay can give the same hashes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    pub format: u32,
    pub build: ContentHash,
    pub content: ContentHash,
    pub scripts: ContentHash,
    pub seed: Seed,
    /// The scene the run starts in.
    pub scene: String,
    /// The tick the run starts at. More than zero if it goes on from a snapshot.
    pub start: u64,
}

/// Something from outside the simulation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// Applied before this tick runs.
    pub tick: u64,
    pub event: Event,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Event {
    Join {
        player: u32,
    },
    Leave {
        player: u32,
    },
    /// Inputs that changed. The others hold.
    Input {
        player: u32,
        values: BTreeMap<String, InputValue>,
    },
    /// An answer from outside, such as a language model's. Those are never the same twice, so the
    /// replay keeps them.
    Answer {
        /// The number the simulation gave its question.
        question: u64,
        text: String,
    },
    /// A person or an agent changed the running game.
    Command(Command),
}

/// Changes to a running game that aren't input.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Command {
    SetAttribute {
        instance: String,
        attribute: String,
        value: Finite,
    },
    Destroy {
        instance: String,
    },
    UnloadScene,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    /// The state before this tick runs.
    pub tick: u64,
    /// From `World::save`.
    pub state: Vec<u8>,
}
