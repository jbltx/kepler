//! Scripts that play a game and check it. The format of UGAS playtests, plus `expect`.
//!
//! ```json
//! { "steps": [
//!   { "set": { "Key.S": 1 } },
//!   { "advance": 1.6 },
//!   { "expect": "player-1", "attributes": { "Health": 95 }, "tags": ["State.Debuff.Burning"] },
//!   { "observe": "in-lava" }
//! ] }
//! ```
//!
//! A script is refused for the same reasons as in UGAS. What the types can't know, the runner has to
//! check: that the instances, inputs, attributes and tags exist. A misspelt tag in `without` would
//! pass otherwise.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Finite, InputValue, ReplayId, Seconds, Seed, StateHash, Text,
    hub::Untrusted,
    value::{json_map, unique_keys},
};

/// Steps that fit together: each `observe` has its own label, and each `load` comes after a `save`
/// with its label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Unchecked")]
pub struct Script {
    #[serde(skip_serializing_if = "Option::is_none")]
    seed: Option<Seed>,
    steps: Vec<Step>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Unchecked {
    #[serde(default)]
    seed: Option<Seed>,
    steps: Vec<Step>,
}

impl Script {
    /// # Errors
    /// If two `observe` steps share a label, or a `load` has no earlier `save`. Names the step.
    pub fn new(seed: Option<Seed>, steps: Vec<Step>) -> Result<Self, String> {
        let (mut observed, mut saved) = (BTreeSet::new(), BTreeSet::new());
        for (i, step) in steps.iter().enumerate() {
            match step {
                Step::Observe(Observe { observe }) if !observed.insert(observe) => {
                    return Err(format!("steps[{i}]: the label {observe:?} is already used"));
                }
                Step::Save(Save { save }) => {
                    saved.insert(save);
                }
                Step::Load(Load { load, .. }) if !saved.contains(load) => {
                    return Err(format!("steps[{i}]: no earlier step saves {load:?}"));
                }
                _ => {}
            }
        }
        Ok(Self { seed, steps })
    }

    /// The runner picks one and reports it if there is none.
    #[must_use]
    pub fn seed(&self) -> Option<Seed> {
        self.seed
    }

    #[must_use]
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }
}

impl TryFrom<Unchecked> for Script {
    type Error = String;

    fn try_from(script: Unchecked) -> Result<Self, String> {
        Self::new(script.seed, script.steps)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Step {
    Set(Set),
    Advance(Advance),
    Observe(Observe),
    Expect(Expect),
    Save(Save),
    Load(Load),
    Destroy(Destroy),
    Unload(Unload),
}

/// Sets inputs of one player. Each one holds until a later `set` names it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    #[serde(deserialize_with = "unique_keys")]
    pub set: BTreeMap<Text, InputValue>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub player: u32,
}

/// Runs `round(seconds * 60)` ticks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advance {
    pub advance: Seconds,
}

/// Puts the state into the report under a label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observe {
    pub observe: Text,
}

/// Fails the playtest unless an instance looks like this. Only what is named is checked. With no
/// attribute or tag, the instance just has to exist.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub expect: Text,
    #[serde(
        default,
        deserialize_with = "unique_keys",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub attributes: BTreeMap<Text, Finite>,
    /// Tags it holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<Text>,
    /// Tags it doesn't hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub without: Vec<Text>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub save: Text,
}

/// Loads the latest save with this label, after `elapsed` seconds of offline time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub load: Text,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed: Option<Seconds>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destroy {
    pub destroy: Text,
}

/// Unloads the scene. Always `{ "unload": true }`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Flag", into = "Flag")]
pub struct Unload;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Flag {
    unload: bool,
}

impl TryFrom<Flag> for Unload {
    type Error = &'static str;

    fn try_from(flag: Flag) -> Result<Self, Self::Error> {
        flag.unload.then_some(Self).ok_or("`unload` must be true")
    }
}

impl From<Unload> for Flag {
    fn from(_: Unload) -> Self {
        Self { unload: true }
    }
}

#[allow(clippy::trivially_copy_pass_by_ref)] // serde passes a reference
fn is_zero(player: &u32) -> bool {
    *player == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub seed: Seed,
    pub ticks: u64,
    /// The state after the last tick.
    pub hash: StateHash,
    #[serde(deserialize_with = "json_map")]
    pub observations: BTreeMap<String, Value>,
    /// Empty if the playtest passed. Without an `expect`, a script that runs to its end passes.
    pub failures: Vec<Failure>,
    pub replay: Option<ReplayId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// Index in [`Script::steps`].
    pub step: u32,
    pub tick: u64,
    /// What was expected, and the value. It can name what somebody else wrote: a script or an
    /// instance of the project.
    pub message: Untrusted,
}
