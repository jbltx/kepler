//! Scripts that play a game and check it. The format of UGAS playtests, plus `expect` and names.
//!
//! ```json
//! { "steps": [
//!   { "set": { "Key.S": 1 } },
//!   { "advance": 1.6 },
//!   { "name": "burnt", "expect": "player-1", "attributes": { "Health": 95 }, "tags": ["State.Debuff.Burning"] },
//!   { "observe": "in-lava" }
//! ] }
//! ```
//!
//! A script is refused for the same reasons as in UGAS. What the types can't know, the runner has to
//! check: that the instances, inputs, attributes and tags exist. A misspelt tag in `without` would
//! pass otherwise.
//!
//! **Names.** A step can have a `name`, so that an edit can say `steps/burnt` in place of `steps/2`.
//! An index moves when somebody puts a step before it. A name doesn't.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _, ser::Error as _};
use serde_json::Value;

use crate::{
    Finite, InputValue, ReplayId, Seconds, Seed, StateHash, Text,
    hub::Untrusted,
    value::{Json, json_map, unique_keys},
};

/// The most characters in the name of a step.
pub const MAX_NAME: usize = 64;

/// Steps that fit together: each `observe` has its own label, each `load` comes after a `save`
/// with its label, and each name is one step's.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Unchecked", into = "Unchecked")]
pub struct Script {
    seed: Option<Seed>,
    steps: Vec<Step>,
    /// One for each step.
    names: Vec<Option<Text>>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Unchecked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seed: Option<Seed>,
    steps: Vec<Named>,
}

/// A step, and its name if it has one: `{ "name": "burnt", "advance": 1.6 }`.
#[derive(Clone, Debug, PartialEq)]
pub struct Named {
    pub name: Option<Text>,
    pub step: Step,
}

impl From<Step> for Named {
    fn from(step: Step) -> Self {
        Self { name: None, step }
    }
}

impl Serialize for Named {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut step = serde_json::to_value(&self.step).map_err(S::Error::custom)?;
        if let (Some(name), Some(step)) = (&self.name, step.as_object_mut()) {
            step.insert("name".into(), name.as_str().into());
        }
        step.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Named {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // `Json` refuses a key that comes twice, which `Value` alone would hide.
        let Json(mut step) = Json::deserialize(d)?;
        let name = step.as_object_mut().and_then(|step| step.remove("name"));
        let name = name.map(Text::deserialize).transpose();
        Ok(Self {
            name: name.map_err(D::Error::custom)?,
            step: Step::deserialize(step).map_err(D::Error::custom)?,
        })
    }
}

/// Whether a step can have this name. It is never a number or `-`, so that a path can't take it
/// for an index.
#[must_use]
pub fn is_name(name: &str) -> bool {
    let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.');
    (1..=MAX_NAME).contains(&name.len())
        && name.chars().all(allowed)
        && name != "-"
        && !name.bytes().all(|b| b.is_ascii_digit())
}

impl Script {
    /// # Errors
    /// If two `observe` steps share a label, or a `load` has no earlier `save`. Names the step.
    pub fn new(seed: Option<Seed>, steps: Vec<Step>) -> Result<Self, String> {
        Self::named(seed, steps.into_iter().map(Named::from).collect())
    }

    /// # Errors
    /// As [`Self::new`], and if a name isn't one that [`is_name`] allows or two steps have it.
    pub fn named(seed: Option<Seed>, steps: Vec<Named>) -> Result<Self, String> {
        let (mut observed, mut saved, mut named) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for (i, Named { name, step }) in steps.iter().enumerate() {
            if let Some(name) = name {
                if !is_name(name.as_str()) {
                    return Err(format!(
                        "steps[{i}]: a name has 1 to {MAX_NAME} letters, digits and `-_.`, and \
                         isn't a number"
                    ));
                }
                if !named.insert(name) {
                    return Err(format!("steps[{i}]: the name {name:?} is already used"));
                }
            }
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
        let (names, steps) = steps
            .into_iter()
            .map(|named| (named.name, named.step))
            .unzip();
        Ok(Self { seed, steps, names })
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

    /// The name of each step, in the order of [`Self::steps`].
    #[must_use]
    pub fn names(&self) -> &[Option<Text>] {
        &self.names
    }
}

impl TryFrom<Unchecked> for Script {
    type Error = String;

    fn try_from(script: Unchecked) -> Result<Self, String> {
        Self::named(script.seed, script.steps)
    }
}

impl From<Script> for Unchecked {
    fn from(script: Script) -> Self {
        let steps = script.names.into_iter().zip(script.steps);
        Self {
            seed: script.seed,
            steps: steps.map(|(name, step)| Named { name, step }).collect(),
        }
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
