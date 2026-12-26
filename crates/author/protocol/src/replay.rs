//! What a replay file holds: enough to run a game again and get the same state at every tick.
//!
//! These types are also written without field names. A new, removed or reordered field needs a new
//! [`FORMAT`].

use std::{collections::BTreeMap, ops::Deref};

use serde::{Deserialize, Serialize};

use crate::{ContentHash, Finite, InputValue, Seed, StateHash, value::unique_keys};

/// The version of the types in this module.
pub const FORMAT: u32 = 1;

/// A recording whose parts fit together. Read them as fields: `replay.journal`.
///
/// Only a run can tell whether the players, instances and questions in the journal exist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Recording")]
pub struct Replay(Recording);

impl Replay {
    /// # Errors
    /// If the format isn't [`FORMAT`], ticks are out of order or outside the run, or the run starts
    /// late without a snapshot.
    pub fn new(recording: Recording) -> Result<Self, &'static str> {
        let Recording {
            header,
            journal,
            snapshots,
            hashes,
        } = &recording;
        if header.format != FORMAT {
            return Err("the replay has another format");
        }
        let start = header.start;
        // The tick after the last one that ran. Input and snapshots can still come before it.
        let end = u64::try_from(hashes.len())
            .ok()
            .and_then(|ticks| start.checked_add(ticks))
            .ok_or("the run is too long")?;
        let run = start..=end;
        if !journal.is_sorted_by_key(|entry| entry.tick) {
            return Err("the ticks of the journal go down");
        }
        if !snapshots.is_sorted_by(|a, b| a.tick < b.tick) {
            return Err("the ticks of the snapshots don't go up");
        }
        let mut ticks = journal
            .iter()
            .map(|entry| entry.tick)
            .chain(snapshots.iter().map(|snapshot| snapshot.tick));
        if !ticks.all(|tick| run.contains(&tick)) {
            return Err("the replay has a tick outside its run");
        }
        if start > 0 && snapshots.first().is_none_or(|first| first.tick != start) {
            return Err("a run that starts after tick 0 needs a snapshot of its start");
        }
        Ok(Self(recording))
    }
}

impl TryFrom<Recording> for Replay {
    type Error = &'static str;

    fn try_from(recording: Recording) -> Result<Self, Self::Error> {
        Self::new(recording)
    }
}

impl Deref for Replay {
    type Target = Recording;

    fn deref(&self) -> &Recording {
        &self.0
    }
}

/// The parts of a [`Replay`], before they are checked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    pub header: Header,
    /// In the order it happened. Ticks never go down.
    pub journal: Vec<Entry>,
    /// Oldest first, one per tick at most. The first one is where the run starts, unless it starts
    /// from the content alone.
    pub snapshots: Vec<Snapshot>,
    /// The hash after each tick, from the first tick of the run.
    pub hashes: Vec<StateHash>,
}

/// What must match before a replay can give the same hashes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Header {
    /// Always [`FORMAT`].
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
        #[serde(deserialize_with = "unique_keys")]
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
