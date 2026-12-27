//! The document of UGAS §14.2 as plain data, and the rules of its form.

use super::{Reason, Refused, refuse};
use crate::Handle;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

/// The version of the documents that this crate writes and reads.
pub const VERSION: i64 = 1;

/// Counters in a document go up to this. It leaves room to count on.
pub(super) const MAX_COUNT: u64 = 1 << 62;

/// The state of one controller, as `schemas/gc_snapshot.json` of UGAS defines it. Text that serde
/// can't read as a `Snapshot` is a [`Reason::Malformed`] document.
///
/// Serde writes a field that is absent as `null`, so that no format loses a field. UGAS leaves such
/// fields out: remove each `null` before you write JSON for other programs. This crate reads both.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Snapshot {
    #[serde(rename = "$schema")]
    pub schema: Option<String>,
    pub kind: Option<Kind>,
    pub version: i64,
    /// The name of the entity, which the caller gives.
    pub owner_actor_id: String,
    /// The caller's own clock when it saved, such as the time of day. [`capture`](super::capture)
    /// leaves it out.
    pub capture_timestamp: Option<f64>,
    pub attribute_sets: Vec<SavedSet>,
    /// First the active effects, in the order they became active. Then the waiting ones, by queue.
    pub active_effects: Vec<Record>,
    pub last_effect_handle: Option<Digits>,
    pub last_grant_handle: Option<Digits>,
    /// The abilities that no effect holds.
    pub granted_abilities: Vec<SavedGrant>,
    #[serde(default, with = "null_if_empty")]
    pub regions: Vec<SavedRegion>,
    /// Gives each application that needs one its own stream.
    pub stream: Option<SavedStream>,
}

/// UGAS has no empty lists and maps in these fields, so they are absent.
mod null_if_empty {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T, S>(value: &T, serializer: S) -> Result<S::Ok, S::Error>
    where
        T: Default + PartialEq + Serialize,
        S: Serializer,
    {
        let filled = (*value != T::default()).then_some(value);
        filled.serialize(serializer)
    }

    pub fn deserialize<'de, T, D>(deserializer: D) -> Result<T, D::Error>
    where
        T: Default + Deserialize<'de>,
        D: Deserializer<'de>,
    {
        Ok(Option::deserialize(deserializer)?.unwrap_or_default())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    GCSnapshot,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSet {
    pub name: String,
    pub attributes: Vec<SavedAttribute>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedAttribute {
    pub name: String,
    pub base_value: f64,
    /// Only to check a load: a different result refuses it. Leave it out if you changed the numbers
    /// of an effect since the save.
    pub current_value: Option<f64>,
}

/// One active or waiting effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub handle: Digits,
    pub effect_class: String,
    pub duration_policy: DurationPolicy,
    pub level: NonZeroU32,
    #[serde(rename = "instigatorGC")]
    pub instigator: Option<String>,
    pub source_ability: Option<String>,
    /// In seconds.
    pub remaining_duration: Option<f64>,
    pub periodic_state: Option<PeriodicState>,
    /// Only for `RunInSequence`.
    pub execution_policy_state: Option<QueuePlace>,
    pub activation_order: Option<i64>,
    pub captured_attributes: Option<Captured>,
    #[serde(default, with = "null_if_empty")]
    pub source_last_values: BTreeMap<String, f64>,
    #[serde(default, with = "null_if_empty")]
    pub set_by_caller_magnitudes: BTreeMap<String, f64>,
    #[serde(default, with = "null_if_empty")]
    pub custom_magnitudes: BTreeMap<String, f64>,
    /// The abilities that it holds, in the order of its effect.
    #[serde(default, with = "null_if_empty")]
    pub grant_handles: Vec<Digits>,
    pub stream: Option<SavedStream>,
}

impl Record {
    /// Its place in its queue. The active one has 0, and so has an effect without a queue.
    pub(super) fn place(&self) -> u64 {
        self.execution_policy_state
            .map_or(0, |state| state.queue_index)
    }

    pub(super) fn is_waiting(&self) -> bool {
        self.place() > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DurationPolicy {
    HasDuration,
    Infinite,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PeriodicState {
    /// Seconds since the last execution, or since the start.
    pub period_elapsed: f64,
    /// Without the one on application.
    pub execution_count: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct QueuePlace {
    pub queue_index: u64,
}

/// Attribute values from the time of the application. No effect of this crate reads them yet.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Captured {
    #[serde(default, with = "null_if_empty")]
    pub source: BTreeMap<String, f64>,
    #[serde(default, with = "null_if_empty")]
    pub target: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedGrant {
    pub ability_class: String,
    pub level: NonZeroU32,
    pub input_id: Option<String>,
    pub handle: Digits,
}

/// A region that the entity is in. This crate has no regions yet, so it refuses each one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SavedRegion {
    pub region: String,
    pub applied_effects: Vec<Digits>,
}

/// A random stream.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedStream {
    pub profile: String,
    pub state: Digits,
    pub increment: Digits,
    pub draws: u64,
}

/// A number that is written as text, because many JSON readers round large numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Digits(pub u64);

impl From<Handle> for Digits {
    fn from(handle: Handle) -> Self {
        Self(handle.0)
    }
}

impl From<Digits> for String {
    fn from(number: Digits) -> Self {
        number.0.to_string()
    }
}

impl TryFrom<String> for Digits {
    type Error = String;

    fn try_from(text: String) -> Result<Self, String> {
        match text.parse::<u64>() {
            // One number has one text, so `007` and `+7` are none.
            Ok(number) if number.to_string() == text => Ok(Self(number)),
            _ => Err(format!(
                "`{text}` is not a number below 2^64 in plain digits"
            )),
        }
    }
}

/// The numbers of one kind of handle must be different, and not above the last one.
fn check_handles(
    what: &str,
    handles: impl Iterator<Item = Digits>,
    last: Option<Digits>,
) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for handle in handles {
        if !seen.insert(handle) {
            return Err(format!("the {what} {} is there twice", handle.0));
        }
    }
    let (first, highest) = (seen.first(), last.or(seen.last().copied()));
    if first.is_some_and(|h| h.0 == 0) || highest.is_some_and(|h| h.0 == 0 || h.0 > MAX_COUNT) {
        return Err(format!("a {what} is out of range"));
    }
    if last.is_some_and(|last| seen.last().is_some_and(|h| *h > last)) {
        return Err(format!("the last {what} is below another one"));
    }
    Ok(())
}

impl SavedStream {
    fn check(&self) -> Result<(), String> {
        if self.increment.0.is_multiple_of(2) {
            return Err("the increment of a random stream is even".into());
        }
        if self.draws > MAX_COUNT {
            return Err("the draws of a random stream are out of range".into());
        }
        Ok(())
    }
}

impl Record {
    fn check(&self) -> Result<(), String> {
        let name = &self.effect_class;
        let bad = |why: &str| Err(format!("a record of `{name}` {why}"));
        let has_duration = self.duration_policy == DurationPolicy::HasDuration;
        if self.remaining_duration.is_some() != has_duration {
            return bad("has a remaining duration and no end, or the other way around");
        }
        if self
            .remaining_duration
            .is_some_and(|left| !left.is_finite() || left <= 0.0)
        {
            return bad("has no time left");
        }
        if let Some(state) = self.periodic_state {
            if !state.period_elapsed.is_finite() || state.period_elapsed < 0.0 {
                return bad("has a `periodElapsed` that is no time");
            }
            if state.execution_count > MAX_COUNT {
                return bad("has an `executionCount` that is out of range");
            }
        }
        if let Some(stream) = &self.stream {
            stream.check()?;
        }
        let maps = [
            &self.source_last_values,
            &self.set_by_caller_magnitudes,
            &self.custom_magnitudes,
        ];
        let captured = self.captured_attributes.iter();
        let captured = captured.flat_map(|c| [&c.source, &c.target]);
        if !maps
            .into_iter()
            .chain(captured)
            .flat_map(BTreeMap::values)
            .all(|value| value.is_finite())
        {
            return bad("has a value that isn't finite");
        }
        if !self.is_waiting() {
            return Ok(());
        }
        let has_begun = self
            .periodic_state
            .is_some_and(|s| s.period_elapsed != 0.0 || s.execution_count != 0);
        if has_begun || self.stream.as_ref().is_some_and(|s| s.draws != 0) {
            return bad("waits, but has executed");
        }
        if !self.grant_handles.is_empty() || self.activation_order.is_some() {
            return bad("waits, but has grants or a rank");
        }
        Ok(())
    }
}

impl Snapshot {
    /// The highest effect handle that was given out, or 0.
    pub(super) fn last_effect(&self) -> u64 {
        let greatest = self.active_effects.iter().map(|r| r.handle).max();
        self.last_effect_handle.or(greatest).map_or(0, |h| h.0)
    }

    /// The highest grant handle that was given out, or 0.
    pub(super) fn last_grant(&self) -> u64 {
        let greatest = self.grant_handles().max();
        self.last_grant_handle.or(greatest).map_or(0, |h| h.0)
    }

    fn grant_handles(&self) -> impl Iterator<Item = Digits> {
        let held = self.active_effects.iter().flat_map(|r| &r.grant_handles);
        let free = self.granted_abilities.iter().map(|g| &g.handle);
        free.chain(held).copied()
    }

    /// The rules that need no content: all of `malformed` in UGAS §14.4.1.
    pub(super) fn check_form(&self) -> Result<(), Refused> {
        if self.version != VERSION {
            let detail = format!("version {}, but only {VERSION} is known", self.version);
            return refuse(Reason::UnsupportedVersion, detail);
        }
        self.check_values()
            .and_then(|()| self.check_records())
            .or_else(|detail| refuse(Reason::Malformed, detail))
    }

    fn check_values(&self) -> Result<(), String> {
        let mut sets = BTreeSet::new();
        for set in &self.attribute_sets {
            if !sets.insert(&set.name) {
                return Err(format!("the attribute set `{}` is there twice", set.name));
            }
            let mut names = BTreeSet::new();
            for attribute in &set.attributes {
                let name = &attribute.name;
                if !names.insert(name) {
                    return Err(format!("the attribute `{name}` is there twice"));
                }
                if !attribute.base_value.is_finite()
                    || attribute.current_value.is_some_and(|v| !v.is_finite())
                {
                    return Err(format!("a value of `{name}` isn't finite"));
                }
            }
        }
        if self.capture_timestamp.is_some_and(|t| !t.is_finite()) {
            return Err("the timestamp isn't finite".into());
        }
        self.stream.as_ref().map_or(Ok(()), SavedStream::check)
    }

    fn check_records(&self) -> Result<(), String> {
        let handles = self.active_effects.iter().map(|r| r.handle);
        check_handles("effect handle", handles.clone(), self.last_effect_handle)?;
        check_handles("grant handle", self.grant_handles(), self.last_grant_handle)?;

        let mut queues: BTreeMap<&str, Vec<u64>> = BTreeMap::new();
        for record in &self.active_effects {
            record.check()?;
            if record.execution_policy_state.is_some() {
                let queue = queues.entry(&record.effect_class).or_default();
                queue.push(record.place());
            }
        }
        for (name, mut places) in queues {
            places.sort_unstable();
            if !places.iter().copied().eq(0..places.len() as u64) {
                return Err(format!("the queue of `{name}` has a gap or a place twice"));
            }
        }
        if !self.active_effects.is_sorted_by_key(Record::is_waiting) {
            return Err("an active record comes after a waiting one".into());
        }
        let active = self.active_effects.iter().filter(|r| !r.is_waiting());
        let ranks: Vec<Option<i64>> = active.map(|r| r.activation_order).collect();
        if !ranks.iter().all(Option::is_none) && !ranks.is_sorted_by(|a, b| a.is_some() && a < b) {
            return Err("the activation orders don't go up, or some are missing".into());
        }
        if ranks
            .iter()
            .flatten()
            .any(|rank| rank.unsigned_abs() > MAX_COUNT)
        {
            return Err("an activation order is out of range".into());
        }

        let known: BTreeSet<Digits> = handles.collect();
        let mut regions = BTreeSet::new();
        for region in &self.regions {
            if !regions.insert(&region.region) {
                return Err(format!("the region `{}` is there twice", region.region));
            }
            if !region.applied_effects.iter().all(|h| known.contains(h)) {
                return Err(format!("no record has a handle of `{}`", region.region));
            }
        }
        Ok(())
    }
}
