//! What a game's designers write: effects, abilities and controller configurations. It never changes while the
//! game runs, so it isn't state. State refers to it by id.

use crate::time::{Schedule, Time};
use kepler_math::Pcg32;
use kepler_math::f64::{clamp, max, min};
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
    TagId,
    TeamId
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
    /// The side it is on. Two different teams are hostile.
    pub team: Option<String>,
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
        let Some(&(x1, y1)) = self.points.get(after) else {
            return y0;
        };
        let (rise, run) = ((y1 - y0) * (x - x0), x1 - x0);
        if rise.is_finite() && run.is_finite() {
            return y0 + rise / run;
        }
        // The value lies between two finite numbers, but a step on the way to it was beyond `f64`.
        // This way none is. It rounds differently, so it isn't for ordinary curves.
        let scale = if run.is_finite() { 1.0 } else { 0.5 };
        let run = x1 * scale - x0 * scale;
        // Each point's share comes from its own distance. As one minus the other weight, a small
        // weight would round to zero, and the point can still be large.
        let share = |y: f64, distance: f64| {
            if distance > 1.0 {
                y * (distance / run)
            } else {
                // The weight alone can be too small for `f64`.
                y * distance / run
            }
        };
        let value = share(y0, x1 * scale - x * scale) + share(y1, x * scale - x0 * scale);
        clamp(value, min(y0, y1), max(y0, y1))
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

    /// `Predictable` (UGAS §9.5 rule 4): whether a client can run it as the authority does. The cost
    /// check of a predicting client skips one that it can't (§8.3), and a prediction that runs one
    /// is unwound (§13.4).
    fn predictable(&self) -> bool {
        true
    }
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
        // A shorter one than the clock tells apart is refused at application (UGAS §9.1 test 6).
        if self
            .period
            .is_some_and(|p| !(p.seconds.is_finite() && p.seconds > 0.0))
        {
            return Err("a period is finite and above zero");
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

/// Whom an ability may hit, seen from its owner (UGAS §17.2).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Affiliation {
    Any,
    /// The same team, and always the owner itself.
    Allied,
    /// Another team.
    Hostile,
    /// Somebody else, and one of the two has no team.
    Neutral,
    SelfOnly,
    #[default]
    ExcludeSelf,
}

impl Affiliation {
    /// Whether a controller on team `other` fits, seen from one on team `own`: the default team model
    /// of UGAS §17.2. `is_self` if the two are the same controller.
    #[must_use]
    pub fn admits(self, own: Option<TeamId>, other: Option<TeamId>, is_self: bool) -> bool {
        let teams = own.zip(other);
        match self {
            Self::Any => true,
            Self::SelfOnly => is_self,
            Self::ExcludeSelf => !is_self,
            Self::Allied => is_self || teams.is_some_and(|(a, b)| a == b),
            Self::Hostile => !is_self && teams.is_some_and(|(a, b)| a != b),
            Self::Neutral => !is_self && teams.is_none(),
        }
    }
}

/// One step of an ability.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    /// Goes on after this many seconds. Zero is no wait.
    WaitDelay(f64),
    ApplyEffectToOwner(EffectId),
    /// Removes all instances, active and waiting. It also runs if the ability is cancelled before it.
    RemoveEffectFromOwner(EffectId),
    /// Applies the effect to the target of the activation. If that names none, to the nearest one.
    /// If nobody fits, it does nothing.
    ApplyEffectToTarget {
        effect: EffectId,
        /// `None` takes the one of the ability.
        max_range: Option<f64>,
        /// `None` takes the target of the ability.
        affiliation: Option<Affiliation>,
    },
    /// [`ApplyEffectToTarget`](Self::ApplyEffectToTarget) that also looks at the tags of a target
    /// (UGAS §10.8). Whom the tags drop is no candidate: the nearest of the others is hit, and a
    /// target that the activation names and the tags drop is hit by nothing.
    ApplyEffectToTagged {
        effect: EffectId,
        max_range: Option<f64>,
        affiliation: Option<Affiliation>,
        /// The target has all of these tags, or one below each.
        require: Vec<TagId>,
        /// The target has none of these tags, nor one below them.
        exclude: Vec<TagId>,
    },
    /// Something to see or hear, such as `PlayMontage`. The simulation only sends an event. Any type
    /// that isn't in UGAS's list of these makes the ability unusable: nobody would run it.
    Presentation(String),
}

/// The types of UGAS §10.7 that a runtime may skip, for [`Task::Presentation`].
pub const PRESENTATION: [&str; 5] = [
    "PlayMontage",
    "PlayMontageAndWait",
    "SpawnProjectile",
    "WaitTargetData",
    "WaitConfirm",
];

/// Something that a controller can do. One grant of it runs at most once at a time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AbilityDef {
    pub name: String,
    /// They describe the ability. The owner doesn't get them.
    pub ability_tags: Vec<Tag>,
    /// While it runs, abilities with one of these tags, or a tag below one, can't start.
    pub block_abilities_with: Vec<TagId>,
    /// When it starts, it cancels the abilities with one of these tags, or a tag below one.
    pub cancel_abilities_with: Vec<TagId>,
    pub required_tags: Vec<TagId>,
    pub blocked_tags: Vec<TagId>,
    /// The owner has them while the ability runs.
    pub owned_tags: Vec<Tag>,
    /// An instant effect.
    pub cost: Option<EffectId>,
    /// An effect that grants a tag below `Cooldown`. The ability can't start while the owner has it.
    pub cooldown: Option<EffectId>,
    /// How far away the target may be. `None` and 0 set no limit.
    pub max_range: Option<f64>,
    /// Whom an activation may name.
    pub target: Option<Affiliation>,
    pub tasks: Vec<Task>,
    /// `None`: it commits as soon as its checks pass.
    pub async_validation: Option<AsyncValidation>,
}

/// The `asyncValidation` marker of UGAS §8.8: an activation waits for a decision of the authority
/// before it commits. See [`validation`](crate::validation).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AsyncValidation {
    /// `false` keeps the synchronous path, as if there were no marker.
    pub required: bool,
    /// What decides, such as `AntiCheat`. The runtime doesn't read it.
    pub kind: Option<String>,
    /// How long the authority waits, in milliseconds of real time. `None`:
    /// [`DEFAULT_TIMEOUT_MS`](crate::validation::DEFAULT_TIMEOUT_MS).
    pub timeout_ms: Option<f64>,
    /// The owning client may predict the activation (UGAS §8.8.4). Requires `required`.
    pub predicted: bool,
}

impl AsyncValidation {
    fn check(&self) -> Result<(), &'static str> {
        if self.timeout_ms.is_some_and(|t| !(t.is_finite() && t > 0.0)) {
            return Err("an asynchronous validation's timeout is finite and positive");
        }
        if self.predicted && !self.required {
            return Err("a predicted asynchronous validation must be required");
        }
        Ok(())
    }
}

fn is_range(range: Option<f64>) -> bool {
    range.is_none_or(|range| range.is_finite() && range >= 0.0)
}

impl AbilityDef {
    /// Whether an activation waits for the authority before it commits (UGAS §8.8.1).
    #[must_use]
    pub fn awaits_validation(&self) -> bool {
        self.async_validation.as_ref().is_some_and(|v| v.required)
    }

    /// Whether `block_abilities_with` or `cancel_abilities_with` of another ability means this one.
    pub(crate) fn has_one_of(&self, tags: &[TagId]) -> bool {
        let mut own = self.ability_tags.iter();
        own.any(|own| tags.iter().any(|tag| own.matches(*tag)))
    }

    /// What makes a runtime refuse to grant it (UGAS §8.3 and §10.7).
    fn check(&self, effects: &BTreeMap<EffectId, EffectDef>) -> Result<(), &'static str> {
        if let Some(cost) = &self.cost {
            let cost = effects.get(cost).ok_or("its cost doesn't exist")?;
            if cost.duration != Duration::Instant {
                return Err("its cost isn't instant");
            }
            if !cost.remove_effects_with.is_empty() {
                return Err("its cost removes effects");
            }
        }
        if let Some(cooldown) = &self.cooldown {
            let cooldown = effects.get(cooldown).ok_or("its cooldown doesn't exist")?;
            let prefix = TagId::of("Cooldown");
            let mut tags = cooldown.granted_tags.iter();
            // An instant effect grants no tags.
            if !tags.any(|tag| tag.id() != prefix && tag.matches(prefix)) {
                return Err("its cooldown grants no tag below `Cooldown`");
            }
            if !cooldown.remove_effects_with.is_empty() {
                return Err("its cooldown removes effects");
            }
        }
        if !is_range(self.max_range) {
            return Err("a range is finite and not negative");
        }
        if let Some(validation) = &self.async_validation {
            validation.check()?;
        }
        for task in &self.tasks {
            match task {
                Task::WaitDelay(seconds) if !(seconds.is_finite() && *seconds >= 0.0) => {
                    return Err("a wait is finite and not negative");
                }
                Task::ApplyEffectToTarget { max_range, .. }
                | Task::ApplyEffectToTagged { max_range, .. }
                    if !is_range(*max_range) =>
                {
                    return Err("a range is finite and not negative");
                }
                Task::ApplyEffectToOwner(effect)
                | Task::RemoveEffectFromOwner(effect)
                | Task::ApplyEffectToTarget { effect, .. }
                | Task::ApplyEffectToTagged { effect, .. }
                    if !effects.contains_key(effect) =>
                {
                    return Err("the effect of a task doesn't exist");
                }
                Task::Presentation(kind) if !PRESENTATION.contains(&kind.as_str()) => {
                    return Err("this crate can't run one of its tasks");
                }
                _ => {}
            }
        }
        Ok(())
    }
}

/// A controller configuration, ready to use.
#[derive(Debug)]
pub(crate) struct Config {
    pub name: String,
    pub attributes: BTreeMap<AttributeId, AttributeDef>,
    /// Each attribute comes after those that its bounds refer to.
    pub order: Vec<AttributeId>,
    /// As they were written.
    pub sets: Vec<(String, Vec<AttributeId>)>,
    pub abilities: Vec<AbilityGrant>,
    pub owned_tags: Vec<Tag>,
    pub team: Option<TeamId>,
}

impl Config {
    fn new(def: ControllerDef) -> Result<Self, &'static str> {
        if def.team.as_deref() == Some("") {
            return Err("a team has a name");
        }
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
            name: def.name,
            attributes,
            order,
            sets,
            abilities: def.abilities,
            owned_tags: def.owned_tags,
            team: def.team.as_deref().map(TeamId::of),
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
    /// The effect, ability, controller or curve.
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
    pub abilities: Vec<AbilityDef>,
    /// The names of all inputs that trigger an ability. Save documents need them: state only has the
    /// ids.
    pub inputs: Vec<String>,
}

/// All definitions of a game, checked.
#[derive(Debug, Default)]
pub struct Content {
    effects: BTreeMap<EffectId, EffectDef>,
    controllers: BTreeMap<ControllerId, Config>,
    curves: BTreeMap<CurveId, CurveDef>,
    abilities: BTreeMap<AbilityId, AbilityDef>,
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
            // UGAS §9.1 test 6 refuses each application then. The content still loads (§9.3 rule 7).
            if effect
                .period
                .is_some_and(|p| !Time::ZERO.tells_apart(p.seconds))
            {
                content.warnings.push(invalid(
                    "a period below 1/6000 s is too short for the clock, so no application works",
                ));
            }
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
        content.add_abilities(definitions.abilities)?;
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

    /// UGAS §4.3: an ability that can't work isn't granted, by nobody. The rest goes on without it.
    fn add_abilities(&mut self, abilities: Vec<AbilityDef>) -> Result<(), InvalidContent> {
        let mut names = BTreeSet::new();
        for ability in abilities {
            let name = ability.name.clone();
            let id = AbilityId::of(&name);
            if !names.insert(id) {
                return Err(InvalidContent { name, why: TWICE });
            }
            match ability.check(&self.effects) {
                Ok(()) => {
                    self.abilities.insert(id, ability);
                }
                Err(why) => self.warnings.push(InvalidContent { name, why }),
            }
        }
        let effects = self.effects.values_mut();
        let effects = effects.map(|e| (&e.name, &mut e.granted_abilities));
        let controllers = self.controllers.values_mut();
        let controllers = controllers.map(|c| (&c.name, &mut c.abilities));
        for (name, grants) in effects.chain(controllers) {
            let before = grants.len();
            grants.retain(|grant| self.abilities.contains_key(&grant.ability));
            if grants.len() < before {
                self.warnings.push(InvalidContent {
                    name: name.clone(),
                    why: "an ability that it grants doesn't exist or can't work, so it is left out",
                });
            }
        }
        Ok(())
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

    /// Whether a controller can ever have this tag, or one below it: a controller owns it, an
    /// effect grants it or an ability gives it while it runs. Tag counts ask for no other tags.
    #[must_use]
    pub fn knows_tag(&self, tag: TagId) -> bool {
        let owned = self.controllers.values().flat_map(|c| &c.owned_tags);
        let granted = self.effects.values().flat_map(|e| &e.granted_tags);
        let running = self.abilities.values().flat_map(|a| &a.owned_tags);
        owned.chain(granted).chain(running).any(|t| t.matches(tag))
    }

    pub(crate) fn controller(&self, id: ControllerId) -> Option<&Config> {
        self.controllers.get(&id)
    }

    /// Whether an ability awaits the authority before it commits (UGAS §8.8). A world of such content
    /// keeps its attempts: see [`validation`](crate::validation).
    #[must_use]
    pub fn awaits_validation(&self) -> bool {
        self.abilities.values().any(AbilityDef::awaits_validation)
    }

    /// `None` also for an ability that can't work: see the [`warnings`](Self::warnings).
    #[must_use]
    pub fn ability(&self, id: AbilityId) -> Option<&AbilityDef> {
        self.abilities.get(&id)
    }

    pub(crate) fn input(&self, id: InputId) -> Option<&str> {
        self.inputs.get(&id).map(String::as_str)
    }

    /// All configurations.
    pub(crate) fn controllers(&self) -> impl Iterator<Item = &Config> {
        self.controllers.values()
    }

    /// The effect of an instance.
    pub(crate) fn known(&self, id: EffectId) -> &EffectDef {
        self.effect(id)
            .expect("the content has every effect in use: call `check` after a load")
    }

    /// The ability of a grant.
    pub(crate) fn granted(&self, id: AbilityId) -> &AbilityDef {
        self.ability(id)
            .expect("the content has every granted ability: call `check` after a load")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An exact number: the sum of `limb[i] * 2^(32 * i)`, in a unit that the caller knows.
    #[derive(Clone)]
    struct Exact(Vec<i128>);

    impl Exact {
        /// In units of 2^-1074, so every finite `f64` is a whole number.
        fn new(value: f64) -> Self {
            let bits = value.to_bits();
            let exponent = (bits >> 52 & 0x7ff) as usize;
            let fraction = i128::from(bits & ((1 << 52) - 1));
            let (mantissa, shift) = match exponent {
                0 => (fraction, 0),
                _ => (fraction | 1 << 52, exponent - 1),
            };
            let mantissa = if value < 0.0 { -mantissa } else { mantissa };
            let mut limbs = vec![0; shift / 32];
            limbs.push(mantissa << (shift % 32));
            Self(limbs).carried()
        }

        /// Every limb but the last one is in `0..2^32`, so the last one has the sign.
        fn carried(mut self) -> Self {
            let mut i = 0;
            while i < self.0.len() {
                let carry = self.0[i] >> 32;
                if carry != 0 && !(carry == -1 && i + 1 == self.0.len()) {
                    self.0[i] &= 0xffff_ffff;
                    match self.0.get_mut(i + 1) {
                        Some(next) => *next += carry,
                        None => self.0.push(carry),
                    }
                }
                i += 1;
            }
            while self.0.last() == Some(&0) {
                self.0.pop();
            }
            self
        }

        fn plus(&self, other: &Self, sign: i128) -> Self {
            let limb = |of: &Self, i: usize| of.0.get(i).copied().unwrap_or(0);
            let length = self.0.len().max(other.0.len());
            let sum = (0..length).map(|i| limb(self, i) + sign * limb(other, i));
            Self(sum.collect()).carried()
        }

        fn times(&self, other: &Self) -> Self {
            let mut product = vec![0; self.0.len() + other.0.len()];
            for (i, a) in self.0.iter().enumerate().filter(|(_, a)| **a != 0) {
                for (j, b) in other.0.iter().enumerate() {
                    product[i + j] += a * b;
                }
            }
            Self(product).carried()
        }

        fn is_negative(&self) -> bool {
            self.0.last().is_some_and(|limb| *limb < 0)
        }

        fn abs(&self) -> Self {
            match self.is_negative() {
                true => Self(Vec::new()).plus(self, -1),
                false => self.clone(),
            }
        }
    }

    /// Whether `value` is the exact one but for a few roundings of the two shares.
    fn is_close(value: f64, x: f64, (x0, y0): (f64, f64), (x1, y1): (f64, f64)) -> bool {
        let [value, x, x0, y0, x1, y1] = [value, x, x0, y0, x1, y1].map(Exact::new);
        // Everything is multiplied by the run, so nothing is divided.
        let run = x1.plus(&x0, -1);
        let first = y0.times(&x1.plus(&x, -1));
        let second = y1.times(&x.plus(&x0, -1));
        let error = value.times(&run).plus(&first.plus(&second, 1), -1).abs();
        // `error <= shares * 2^-50 + run * 2^-1073`: the last part is for results near zero.
        let shares = first.abs().plus(&second.abs(), 1);
        let limit = shares.plus(&run.times(&Exact(vec![0, 1 << 19])), 1);
        let limit_error = error.times(&Exact(vec![0, 1 << 18]));
        !limit.plus(&limit_error, -1).is_negative()
    }

    fn at(x: f64, points: [(f64, f64); 2]) -> f64 {
        let curve = CurveDef {
            name: String::new(),
            points: points.to_vec(),
        };
        curve.check().unwrap();
        curve.at(x)
    }

    #[test]
    fn the_exact_check_knows_right_from_wrong() {
        let near = |value| is_close(value, 2.0, (1.0, -3.0), (5.0, 5.0));
        assert!(near(-1.0) && near(-1.0 - f64::EPSILON));
        assert!(!near(-1.0 + 1e-13) && !near(-1.0 - 1e-13) && !near(1.0) && !near(0.0));
        let max = f64::MAX;
        let near = |value| is_close(value, 0.0, (-max, max), (max, -max / 2.0));
        assert!(near(max / 4.0) && !near(max / 4.0 * (1.0 + 1e-13)) && !near(-max / 4.0));
    }

    #[test]
    fn a_point_keeps_its_share_next_to_the_other_point() {
        let max = f64::MAX;
        let next = 1.0 + f64::EPSILON;
        for (x, points, value) in [
            (1.0, [(-1e20, 1e300), (2.0, 0.0)], 1e280),
            (1.0, [(-1e20, -1e300), (2.0, 0.0)], -1e280),
            (2.0, [(1.0, 0.0), (1e20, 1e300)], 1e280),
            // The weight of the first point is 2^-1076, which `f64` lacks.
            (1.0, [(-max, max), (next, 0.0)], f64::EPSILON),
        ] {
            let seen = at(x, points);
            assert!((seen / value - 1.0).abs() < 1e-15, "{points:?}: {seen}");
            assert!(is_close(seen, x, points[0], points[1]), "{points:?}");
        }
    }

    /// At a distance of one, the weight is not rounded on its own. Both ways are close, but only one
    /// gives the same bits as before.
    #[test]
    fn a_share_one_level_away_is_divided_last() {
        let points = [(1.0, -9e307), (4.0, 9e307)];
        let value: f64 = -9e307 * (2.0 / 3.0) + 9e307 / 3.0;
        assert_ne!(value, -9e307 * (2.0 / 3.0) + 9e307 * (1.0 / 3.0));
        assert_eq!(at(2.0, points).to_bits(), value.to_bits());
    }

    #[test]
    fn a_curve_is_close_to_the_exact_value() {
        let mut numbers = vec![0.0];
        for size in [
            f64::from_bits(1),
            f64::MIN_POSITIVE,
            1e-300,
            1e-20,
            0.3,
            1.0,
            2.0,
            7.0,
            4_294_967_295.0,
            1e20,
            1e155,
            1e292,
            1e300,
            f64::MAX / 2.0,
            f64::MAX,
        ] {
            numbers.extend([size, -size]);
        }
        let mut random = Pcg32::new(100, 0);
        let mut pick = |from: &[f64]| from[random.next_u32() as usize % from.len()];
        let (mut far, mut wide, mut ordinary) = (0, 0, 0);
        for _ in 0..60_000 {
            let mut levels = [pick(&numbers), pick(&numbers), pick(&numbers)];
            // Often, the level is right next to one of the points.
            match pick(&[0.0, 1.0, 2.0]) {
                0.0 => levels[1] = levels[0].next_up(),
                1.0 => levels[1] = levels[2].next_down(),
                _ => {}
            }
            let [x0, x, x1] = levels;
            if !(x0 < x && x < x1 && x0.is_finite() && x1.is_finite()) {
                continue;
            }
            let (y0, y1) = (pick(&numbers), pick(&numbers));
            let points = [(x0, y0), (x1, y1)];
            let seen = at(x, points);
            let (rise, run) = ((y1 - y0) * (x - x0), x1 - x0);
            if rise.is_finite() && run.is_finite() {
                let old = y0 + (y1 - y0) * (x - x0) / (x1 - x0);
                assert_eq!(seen.to_bits(), old.to_bits(), "{x} in {points:?}");
                ordinary += 1;
                continue;
            }
            assert!(
                is_close(seen, x, points[0], points[1]),
                "{x} in {points:?}: {seen}"
            );
            assert!(
                min(y0, y1) <= seen && seen <= max(y0, y1),
                "{x} in {points:?}"
            );
            far += 1;
            wide += u32::from(run.is_infinite());
        }
        assert!(
            far > 2_000 && wide > 200 && ordinary > 2_000,
            "{far} {wide} {ordinary}"
        );
    }
}
