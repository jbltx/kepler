//! What a game's designers write: effects and controller configurations. It never changes while the
//! game runs, so it isn't state. State refers to it by id.

use crate::time::{Schedule, Time};
use kepler_math::Pcg32;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;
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

ids!(
    AbilityId,
    AttributeId,
    ControllerId,
    CurveId,
    EffectId,
    InputId,
    TagId
);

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

/// Attributes that belong together, such as those of a vehicle. The name only matters in save
/// documents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AttributeSet {
    pub name: String,
    pub attributes: Vec<AttributeDef>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ControllerDef {
    pub name: String,
    /// All attributes of a controller have different names, also those of two sets.
    pub attribute_sets: Vec<AttributeSet>,
    /// Granted when the controller is made, in this order.
    pub abilities: Vec<AbilityGrant>,
    /// Tags that the controller always has.
    pub owned_tags: Vec<Tag>,
}

/// An ability that a controller or an effect gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AbilityGrant {
    pub ability: AbilityId,
    pub level: NonZeroU32,
    /// The input that triggers it.
    pub input: Option<InputId>,
}

impl AbilityGrant {
    /// At level 1, without an input.
    #[must_use]
    pub fn new(ability: AbilityId) -> Self {
        Self {
            ability,
            level: NonZeroU32::MIN,
            input: None,
        }
    }
}

/// Numbers by level: straight lines between the points, flat outside them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CurveDef {
    pub name: String,
    /// The level and the number there. Levels go up.
    pub points: Vec<(f64, f64)>,
}

impl CurveDef {
    fn check(&self) -> Result<(), &'static str> {
        if self.points.is_empty() {
            return Err("a curve has at least one point");
        }
        if self
            .points
            .iter()
            .any(|(x, y)| !x.is_finite() || !y.is_finite())
        {
            return Err("the points of a curve are finite");
        }
        if self.points.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err("the points of a curve go up");
        }
        Ok(())
    }

    fn at(&self, x: f64) -> f64 {
        let after = self.points.partition_point(|point| point.0 <= x);
        if after == 0 {
            return self.points[0].1;
        }
        let (x0, y0) = self.points[after - 1];
        // On a point, the next one plays no part: its difference can be beyond `f64`.
        if x == x0 {
            return y0;
        }
        match self.points.get(after) {
            Some((x1, y1)) => y0 + (y1 - y0) * (x - x0) / (x1 - x0),
            None => y0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Magnitude {
    Value(f64),
    /// The curve at the level of the application, times `factor`. An application fails if the content
    /// lacks the curve.
    Curve {
        curve: CurveId,
        factor: f64,
    },
}

impl Magnitude {
    /// `None` if there is no such curve, or no finite result.
    pub(crate) fn at(&self, content: &Content, level: NonZeroU32) -> Option<f64> {
        match self {
            Self::Value(value) => Some(*value),
            Self::Curve { curve, factor } => {
                let value = factor * content.curves.get(curve)?.at(f64::from(level.get()));
                value.is_finite().then_some(value)
            }
        }
    }

    fn is_finite(&self) -> bool {
        match self {
            Self::Value(number) | Self::Curve { factor: number, .. } => number.is_finite(),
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

impl Operation {
    /// What a write makes of a Base Value.
    pub(crate) fn write(self, base: f64, magnitude: f64) -> f64 {
        match self {
            Self::Add | Self::AddPost => base + magnitude,
            Self::Multiply => base * magnitude,
            Self::Override => magnitude,
        }
    }
}

/// One change of a Base Value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Change {
    pub attribute: AttributeId,
    pub operation: Operation,
    pub magnitude: f64,
}

/// Code that takes part in the executions of an effect, such as a damage roll.
///
/// It runs before anything of the execution is written. Its changes are written after the effect's
/// modifiers, in the same write. The result must depend on nothing but `self` and `random`, and
/// `self` must never change: a snapshot doesn't hold it.
pub trait Calculation: fmt::Debug + Send + Sync {
    /// `random` is the stream of this instance. It is part of the state, and goes on with the next
    /// execution.
    fn execute(&self, random: &mut Pcg32) -> Vec<Change>;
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

#[derive(Clone, Debug, Default)]
pub struct EffectDef {
    pub name: String,
    pub duration: Duration,
    pub period: Option<Period>,
    pub modifiers: Vec<Modifier>,
    /// They run on each execution, in this order.
    pub calculations: Vec<Arc<dyn Calculation>>,
    pub granted_tags: Vec<Tag>,
    /// Each active instance grants these, and takes them back when it ends.
    pub granted_abilities: Vec<AbilityGrant>,
    /// They describe the effect, for `remove_effects_with`. The target doesn't get them.
    pub effect_tags: Vec<Tag>,
    pub required_tags: Vec<TagId>,
    pub blocked_tags: Vec<TagId>,
    pub execution_policy: ExecutionPolicy,
    pub max_instances: Option<u32>,
    pub overflow_policy: OverflowPolicy,
    /// The highest one wins among `Override` modifiers.
    pub priority: i64,
    pub cues: Vec<Tag>,
    /// An application removes the other effects of the target that grant or carry one of these tags,
    /// or a tag below one.
    pub remove_effects_with: Vec<TagId>,
    /// Applied in this order when an instance expires, but not when it is removed.
    pub expiration_effects: Vec<EffectId>,
}

impl EffectDef {
    /// Whether `remove_effects_with` of another effect means this one.
    pub(crate) fn has_one_of(&self, tags: &[TagId]) -> bool {
        let mut own = self.granted_tags.iter().chain(&self.effect_tags);
        own.any(|own| tags.iter().any(|tag| own.matches(*tag)))
    }

    /// Whether every number that an application at this level needs has a value. A modifier of an
    /// attribute that the target lacks is skipped, so it can't fail either.
    pub(crate) fn has_magnitudes(
        &self,
        content: &Content,
        level: NonZeroU32,
        has: impl Fn(AttributeId) -> bool,
    ) -> bool {
        self.modifiers
            .iter()
            .all(|m| !has(m.attribute) || m.magnitude.at(content, level).is_some())
    }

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

    /// When an instance executes, if the effect is periodic. `age` as in [`Schedule`].
    pub(crate) fn schedule(&self, start: Time, age: Time) -> Option<Schedule> {
        self.period.map(|period| Schedule {
            start,
            age,
            period: period.seconds,
        })
    }

    /// When an instance ends: at `end`, or at the execution that is due then.
    pub(crate) fn end(&self, start: Time, age: Time, end: Time) -> Time {
        self.schedule(start, age).map_or(end, |s| s.matched(end))
    }

    fn check(&self) -> Result<(), &'static str> {
        match &self.duration {
            Duration::Instant if self.period.is_some() => {
                return Err("an instant effect has no period");
            }
            Duration::Instant if !self.granted_tags.is_empty() => {
                return Err("an instant effect can't grant tags");
            }
            Duration::Instant if !self.granted_abilities.is_empty() => {
                return Err("an instant effect can't grant abilities");
            }
            Duration::Instant | Duration::Infinite if !self.expiration_effects.is_empty() => {
                return Err("only an effect with a duration expires");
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
        let length = match &self.duration {
            Duration::HasDuration(length) => Some(length),
            _ => None,
        };
        let mut magnitudes = self.modifiers.iter().map(|m| &m.magnitude).chain(length);
        if magnitudes.any(|m| !m.is_finite()) {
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
    /// As they were written.
    pub sets: Vec<(String, Vec<AttributeId>)>,
    pub abilities: Vec<AbilityGrant>,
    pub owned_tags: Vec<Tag>,
}

impl Config {
    fn new(def: ControllerDef) -> Result<Self, &'static str> {
        let mut attributes = BTreeMap::new();
        let mut sets: Vec<(String, Vec<AttributeId>)> = vec![];
        for set in &def.attribute_sets {
            if sets.iter().any(|(name, _)| *name == set.name) {
                return Err("two attribute sets have the same name");
            }
            let ids = set.attributes.iter().map(|a| AttributeId::of(&a.name));
            sets.push((set.name.clone(), ids.collect()));
        }
        for attribute in def.attribute_sets.into_iter().flat_map(|s| s.attributes) {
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
            sets,
            abilities: def.abilities,
            owned_tags: def.owned_tags,
        })
    }

    /// The attributes of a set.
    pub fn set(&self, name: &str) -> Option<&[AttributeId]> {
        let mut sets = self.sets.iter();
        sets.find(|set| set.0 == name).map(|set| &set.1[..])
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InvalidContent {
    /// The effect, controller or curve.
    pub name: String,
    pub why: &'static str,
}

impl fmt::Display for InvalidContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "`{}`: {}", self.name, self.why)
    }
}

impl std::error::Error for InvalidContent {}

/// Everything that designers wrote.
#[derive(Clone, Debug, Default)]
pub struct Definitions {
    pub effects: Vec<EffectDef>,
    pub controllers: Vec<ControllerDef>,
    pub curves: Vec<CurveDef>,
    /// The names of all abilities. Save documents need them: state only has the ids.
    pub abilities: Vec<String>,
    /// The names of all inputs that trigger an ability, for save documents too.
    pub inputs: Vec<String>,
}

/// All definitions of a game, checked.
#[derive(Debug, Default)]
pub struct Content {
    effects: BTreeMap<EffectId, EffectDef>,
    controllers: BTreeMap<ControllerId, Config>,
    curves: BTreeMap<CurveId, CurveDef>,
    abilities: BTreeMap<AbilityId, String>,
    inputs: BTreeMap<InputId, String>,
    warnings: Vec<InvalidContent>,
}

const TWICE: &str = "two definitions have this name";

impl Content {
    /// # Errors
    /// If a definition can't work, or two have the same name. What UGAS asks to leave out instead is
    /// in the [`warnings`](Self::warnings).
    pub fn new(definitions: Definitions) -> Result<Self, InvalidContent> {
        let mut content = Self::default();
        for mut effect in definitions.effects {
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
        for controller in definitions.controllers {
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
        content.add_curves(definitions.curves);
        let abilities = definitions.abilities.into_iter();
        content.abilities = abilities.map(|name| (AbilityId::of(&name), name)).collect();
        let inputs = definitions.inputs.into_iter();
        content.inputs = inputs.map(|name| (InputId::of(&name), name)).collect();
        content.drop_unknown_expiration_effects();
        Ok(content)
    }

    /// UGAS §9.4.2: a curve that can't work is refused, and so are all curves of a repeated name. The
    /// rest of the content loads.
    fn add_curves(&mut self, curves: Vec<CurveDef>) {
        let mut names = BTreeMap::new();
        for curve in &curves {
            *names.entry(CurveId::of(&curve.name)).or_insert(0) += 1;
        }
        for curve in curves {
            let id = CurveId::of(&curve.name);
            let checked = if names[&id] > 1 {
                Err(TWICE)
            } else {
                curve.check()
            };
            match checked {
                Ok(()) => {
                    self.curves.insert(id, curve);
                }
                Err(why) => self.warnings.push(InvalidContent {
                    name: curve.name,
                    why,
                }),
            }
        }
    }

    /// UGAS §9.2: such an entry counts as absent.
    fn drop_unknown_expiration_effects(&mut self) {
        let known: BTreeSet<EffectId> = self.effects.keys().copied().collect();
        for effect in self.effects.values_mut() {
            let before = effect.expiration_effects.len();
            effect.expiration_effects.retain(|id| known.contains(id));
            if effect.expiration_effects.len() < before {
                self.warnings.push(InvalidContent {
                    name: effect.name.clone(),
                    why: "an expiration effect doesn't exist, so it is left out",
                });
            }
        }
    }

    /// What is wrong, but doesn't stop the rest from working. Show it to the designers.
    #[must_use]
    pub fn warnings(&self) -> &[InvalidContent] {
        &self.warnings
    }

    #[must_use]
    pub fn effect(&self, id: EffectId) -> Option<&EffectDef> {
        self.effects.get(&id)
    }

    pub(crate) fn controller(&self, id: ControllerId) -> Option<&Config> {
        self.controllers.get(&id)
    }

    pub(crate) fn ability(&self, id: AbilityId) -> Option<&str> {
        self.abilities.get(&id).map(String::as_str)
    }

    pub(crate) fn input(&self, id: InputId) -> Option<&str> {
        self.inputs.get(&id).map(String::as_str)
    }

    /// The attributes of a set with this name, in any controller. `None` if there is no such set.
    pub(crate) fn attribute_set(&self, name: &str) -> Option<Vec<AttributeId>> {
        let mut sets = self.controllers.values().filter_map(|c| c.set(name));
        let first = sets.next()?.to_vec();
        Some(sets.fold(first, |all, set| [&all, set].concat()))
    }

    /// The effect of an instance.
    pub(crate) fn known(&self, id: EffectId) -> &EffectDef {
        self.effect(id)
            .expect("the content has every effect in use: call `check` after a load")
    }
}
