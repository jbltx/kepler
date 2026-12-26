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

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Finite, InputValue, ReplayId, Seed, StateHash};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Script {
    /// The runner picks one and reports it if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seed: Option<Seed>,
    pub steps: Vec<Step>,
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

/// Sets inputs of one player. They hold until the next `set`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Set {
    pub set: BTreeMap<String, InputValue>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub player: u32,
}

/// Runs `round(seconds * 60)` ticks.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Advance {
    pub advance: Finite,
}

/// Puts the state into the report under a label.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Observe {
    pub observe: String,
}

/// Fails the playtest unless an instance looks like this. Only what is named is checked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    pub expect: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub attributes: BTreeMap<String, Finite>,
    /// Tags it holds.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Tags it doesn't hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub without: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Save {
    pub save: String,
}

/// Loads the latest save with this label, after `elapsed` seconds of offline time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Load {
    pub load: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub elapsed: Option<Finite>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Destroy {
    pub destroy: String,
}

/// `{ "unload": true }`
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Unload {
    pub unload: bool,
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
    pub observations: BTreeMap<String, Value>,
    /// Empty if the playtest passed.
    pub failures: Vec<Failure>,
    pub replay: Option<ReplayId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    /// Index in [`Script::steps`].
    pub step: u32,
    pub tick: u64,
    pub message: String,
}
