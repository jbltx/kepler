//! What a game's designers write: effects and controller configurations. It never changes while the
//! game runs, so it isn't state. State refers to it by id.

use crate::Time;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use xxhash_rust::xxh3::xxh3_64;

macro_rules! ids {
    ($($name:ident),+) => {$(
        /// Comes from the name alone, so that it stays the same when other content changes.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        pub struct $name(u64);

        impl $name {
            #[must_use]
            pub fn of(name: &str) -> Self {
                Self(xxh3_64(name.as_bytes()))
            }
        }
    )+};
}

ids!(AttributeId, ControllerId, EffectId, TagId);

/// A tag such as `State.Debuff.Stunned`, which also counts as `State.Debuff` and `State`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    name: String,
    /// The tag itself, then its parents.
    lineage: Vec<TagId>,
}

impl Tag {
    #[must_use]
    pub fn new(name: &str) -> Self {
        let parents = name.rmatch_indices('.').map(|(dot, _)| &name[..dot]);
        Self {
            name: name.to_owned(),
            lineage: std::iter::once(name)
                .chain(parents)
                .map(TagId::of)
                .collect(),
        }
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn id(&self) -> TagId {
        self.lineage[0]
    }

    /// Whether this tag is `other` or below it.
    #[must_use]
    pub fn matches(&self, other: TagId) -> bool {
        self.lineage.contains(&other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bound {
    Value(f64),
    /// The Current Value of another attribute of the same controller.
    Attribute(AttributeId),
}

#[derive(Clone, Debug, PartialEq)]
pub struct AttributeDef {
    pub name: String,
    /// The Base Value at the start. It may lie outside the bounds until the first write.
    pub base: f64,
    pub min: Option<Bound>,
    pub max: Option<Bound>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControllerDef {
    pub name: String,
    pub attributes: Vec<AttributeDef>,
    /// Tags that the controller always has.
    pub owned_tags: Vec<Tag>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Magnitude {
    Value(f64),
    /// Names something that the content lacks, such as a curve. An application that needs it fails.
    Unresolved(String),
}

impl Magnitude {
    pub(crate) fn value(&self) -> Option<f64> {
        match self {
            Self::Value(value) => Some(*value),
            Self::Unresolved(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Add,
    Multiply,
    AddPost,
    Override,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Modifier {
    pub attribute: AttributeId,
    pub operation: Operation,
    pub magnitude: Magnitude,
    /// `Multiply` modifiers with the same channel add up before they multiply.
    pub channel: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Duration {
    #[default]
    Instant,
    /// In seconds.
    HasDuration(Magnitude),
    Infinite,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Period {
    pub seconds: f64,
    pub execute_on_application: bool,
}

/// What a second application of an effect does while the first one lasts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExecutionPolicy {
    #[default]
    RunInParallel,
    RunInSequence,
    RunInMerge,
}

/// What an application does when there are `max_instances` already.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OverflowPolicy {
    #[default]
    Reject,
    RefreshDuration,
    ReplaceOldest,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct EffectDef {
    pub name: String,
    pub duration: Duration,
    pub period: Option<Period>,
    pub modifiers: Vec<Modifier>,
    pub granted_tags: Vec<Tag>,
    pub required_tags: Vec<TagId>,
    pub blocked_tags: Vec<TagId>,
    pub execution_policy: ExecutionPolicy,
    pub max_instances: Option<u32>,
    pub overflow_policy: OverflowPolicy,
    /// The highest one wins among `Override` modifiers.
    pub priority: i64,
    pub cues: Vec<Tag>,
}

impl EffectDef {
    /// The modifiers that an execution writes to the Base Value.
    pub(crate) fn written(&self) -> impl Iterator<Item = &Modifier> {
        self.modifiers.iter().filter(|m| {
            self.duration == Duration::Instant
                || (self.period.is_some() && m.operation != Operation::Multiply)
        })
    }

    /// The modifiers that change the Current Value while the effect runs.
    pub(crate) fn held(&self) -> impl Iterator<Item = &Modifier> {
        self.modifiers
            .iter()
            .filter(|m| self.period.is_none() || m.operation == Operation::Multiply)
    }

    /// When an instance ends: at `end`, or at the execution that is due then.
    pub(crate) fn end(&self, start: Time, end: Time) -> Time {
        self.period
            .map_or(end, |period| end.matched_to(start, period.seconds))
    }

    fn check(&self) -> Result<(), &'static str> {
        match &self.duration {
            Duration::Instant if self.period.is_some() => {
                return Err("an instant effect has no period");
            }
            Duration::Instant if !self.granted_tags.is_empty() => {
                return Err("an instant effect can't grant tags");
            }
            Duration::HasDuration(Magnitude::Value(seconds))
                if Time::duration(*seconds).is_none() =>
            {
                return Err("a duration is finite and above zero");
            }
            _ => {}
        }
        if self.period.is_some_and(|p| {
            Time::from_seconds(p.seconds).is_none_or(|period| period < Time::MIN_PERIOD)
        }) {
            return Err("a period is finite and at least 1/6000 s");
        }
        if self.max_instances == Some(0) {
            return Err("the cap on instances is at least 1");
        }
        if self
            .modifiers
            .iter()
            .any(|m| m.magnitude.value().is_some_and(|v| !v.is_finite()))
        {
            return Err("a magnitude is finite");
        }
        Ok(())
    }
}

/// A controller configuration, ready to use.
#[derive(Debug)]
pub(crate) struct Config {
    pub attributes: BTreeMap<AttributeId, AttributeDef>,
    /// Each attribute comes after those that its bounds refer to.
    pub order: Vec<AttributeId>,
    pub owned_tags: Vec<Tag>,
}

impl Config {
    fn new(def: ControllerDef) -> Result<Self, &'static str> {
        let mut attributes = BTreeMap::new();
        for attribute in def.attributes {
            let bounds = [attribute.min, attribute.max];
            if !attribute.base.is_finite()
                || bounds
                    .iter()
                    .any(|b| matches!(b, Some(Bound::Value(v)) if !v.is_finite()))
            {
                return Err("base values and bounds are finite");
            }
            if attributes
                .insert(AttributeId::of(&attribute.name), attribute)
                .is_some()
            {
                return Err("two attributes have the same name");
            }
        }
        let mut order = vec![];
        let mut placed = BTreeSet::new();
        while order.len() < attributes.len() {
            let before = order.len();
            for (id, attribute) in &attributes {
                let ready = [attribute.min, attribute.max].iter().all(|b| match b {
                    Some(Bound::Attribute(other)) => placed.contains(other),
                    _ => true,
                });
                if ready && placed.insert(*id) {
                    order.push(*id);
                }
            }
            if order.len() == before {
                return Err("a bound refers to an unknown attribute, or bounds form a circle");
            }
        }
        Ok(Self {
            attributes,
            order,
            owned_tags: def.owned_tags,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidContent {
    /// The effect or controller.
    pub name: String,
    pub why: &'static str,
}

impl fmt::Display for InvalidContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`: {}", self.name, self.why)
    }
}

impl std::error::Error for InvalidContent {}

/// All definitions of a game, checked.
#[derive(Debug, Default)]
pub struct Content {
    effects: BTreeMap<EffectId, EffectDef>,
    controllers: BTreeMap<ControllerId, Config>,
}

impl Content {
    /// # Errors
    /// If a definition can't work, or two have the same name.
    pub fn new(
        effects: Vec<EffectDef>,
        controllers: Vec<ControllerDef>,
    ) -> Result<Self, InvalidContent> {
        const TWICE: &str = "two definitions have this name";
        let mut content = Self::default();
        for mut effect in effects {
            let name = effect.name.clone();
            let invalid = |why| InvalidContent {
                name: name.clone(),
                why,
            };
            effect.check().map_err(invalid)?;
            // A cue listed twice is sent once.
            let mut seen = BTreeSet::new();
            effect.cues.retain(|cue| seen.insert(cue.id()));
            let id = EffectId::of(&name);
            if content.effects.insert(id, effect).is_some() {
                return Err(invalid(TWICE));
            }
        }
        for controller in controllers {
            let name = controller.name.clone();
            let invalid = |why| InvalidContent {
                name: name.clone(),
                why,
            };
            let config = Config::new(controller).map_err(invalid)?;
            let id = ControllerId::of(&name);
            if content.controllers.insert(id, config).is_some() {
                return Err(invalid(TWICE));
            }
        }
        Ok(content)
    }

    #[must_use]
    pub fn effect(&self, id: EffectId) -> Option<&EffectDef> {
        self.effects.get(&id)
    }

    pub(crate) fn controller(&self, id: ControllerId) -> Option<&Config> {
        self.controllers.get(&id)
    }

    /// The effect of an instance.
    pub(crate) fn known(&self, id: EffectId) -> &EffectDef {
        self.effect(id)
            .expect("the content has every effect in use: call `check` after a load")
    }
}
