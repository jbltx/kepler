use crate::content::{
    AbilityGrant, Bound, Change, Config, Content, EffectDef, Modifier, Operation,
};
use crate::time::{Schedule, Time};
use crate::trace::{Clamp, Side};
use crate::{AbilityId, AttributeId, ControllerId, EffectId, InputId, TagId, TeamId};
use kepler_ecs::{Component, Entity};
use kepler_math::Pcg32;
use kepler_math::f64::clamp;
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::num::NonZeroU32;

/// Names one application on one entity. An entity never gives the same handle twice, also not after it
/// got another controller. Only a save document takes it back to the handles of the save.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Handle(pub(crate) u64);

impl Handle {
    /// The handle as a number, such as for a script to keep. It is never 0: the first is 1.
    #[must_use]
    pub const fn to_bits(self) -> u64 {
        self.0
    }
}

/// Names one grant of an ability on one entity. Later grants have higher ones, and an entity never
/// gives the same one twice, except after a save document as for [`Handle`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GrantHandle(pub(crate) u64);

/// An ability that an entity has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Grant {
    pub handle: GrantHandle,
    pub ability: AbilityId,
    pub level: NonZeroU32,
    pub input: Option<InputId>,
    /// The active effect that holds the grant and takes it back. `None` if the configuration or a
    /// call granted it.
    pub source: Option<Handle>,
}

/// Who applied an effect.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Source {
    /// `None` after a load of a document that names nobody. The entity may also be gone.
    pub instigator: Option<Entity>,
    /// If its cost, its cooldown or a task applied it.
    pub ability: Option<AbilityId>,
}

/// An ability that runs. Between two calls, it waits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Activation {
    pub grant: GrantHandle,
    pub ability: AbilityId,
    /// That of the grant.
    pub level: NonZeroU32,
    /// The one that the activation named. It may be gone.
    pub target: Option<Entity>,
    /// The index of the task that waits.
    pub task: usize,
    /// When the wait is over.
    pub due: Time,
    /// Orders the waits of all controllers by when they began.
    pub rank: u64,
    /// Gives each effect that needs one its own stream (UGAS §9.5).
    pub stream: Pcg32,
    /// Its cleanup runs, so nothing may cancel it again. Always `false` between two calls.
    pub ending: bool,
}

/// An active effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Running {
    pub handle: Handle,
    pub effect: EffectId,
    pub level: NonZeroU32,
    /// Orders the active effects of all controllers by when they became active.
    pub rank: u64,
    pub start: Time,
    /// As in [`Schedule`].
    pub age: Time,
    /// `None` for an infinite effect.
    pub end: Option<Time>,
    /// Without the one on application.
    pub executions: u64,
    /// If the effect has calculations.
    pub stream: Option<Pcg32>,
    pub source: Source,
    /// The abilities that it granted are being cancelled, so nothing may remove it again. Always
    /// `false` between two calls.
    pub ending: bool,
}

impl Running {
    pub fn schedule(&self, effect: &EffectDef) -> Option<Schedule> {
        effect.schedule(self.start, self.age)
    }

    /// When the next execution is due, if that is before the end or at it.
    pub fn next_execution(&self, effect: &EffectDef) -> Option<Time> {
        let schedule = self.schedule(effect)?;
        let due = schedule.execution(self.executions.saturating_add(1));
        self.end.is_none_or(|end| due <= end).then_some(due)
    }
}

/// An effect in a `RunInSequence` queue. It does nothing yet.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Waiting {
    pub handle: Handle,
    pub effect: EffectId,
    pub level: NonZeroU32,
    /// Evaluated when it was applied. `None` for an infinite effect.
    pub duration: Option<Time>,
    /// Drawn when it was applied, if the effect has calculations.
    pub stream: Option<Pcg32>,
    pub source: Source,
}

/// The attributes and effects of an entity. Tag counts and Current Values follow from these, so
/// they aren't stored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Controller {
    pub config: ControllerId,
    /// The Base Values.
    pub base: BTreeMap<AttributeId, f64>,
    /// In the order they became active.
    pub running: Vec<Running>,
    /// In the order they were applied.
    pub waiting: Vec<Waiting>,
    pub last_handle: u64,
    /// In the order they were made.
    pub grants: Vec<Grant>,
    pub last_grant: u64,
    /// In the order they started. A grant has at most one.
    pub activations: Vec<Activation>,
    /// Gives each application and activation that needs one its own stream, and nothing else (UGAS
    /// §9.5).
    pub stream: Pcg32,
    pub team: Option<TeamId>,
    /// Orders all controllers by when they were made.
    pub born: u64,
}

/// A modifier that changes a Current Value now.
pub(crate) struct Held<'a> {
    pub running: &'a Running,
    pub modifier: &'a Modifier,
    /// At the level of the instance.
    pub value: f64,
    pub priority: i64,
}

/// Current Values during one call. `None` if the controller lacks the attribute.
type Known = BTreeMap<AttributeId, Option<f64>>;

fn referred(bounds: [Option<Bound>; 2]) -> impl Iterator<Item = AttributeId> {
    bounds.into_iter().filter_map(|bound| match bound {
        Some(Bound::Attribute(other)) => Some(other),
        _ => None,
    })
}

/// `min` wins if the bounds cross. NaN if a bound is NaN: there is no telling where it lies.
fn clamped(value: f64, bounds: [Option<Bound>; 2], known: &Known) -> f64 {
    let [min, max] = bounds.map(|bound| match bound {
        Some(Bound::Value(value)) => Some(value),
        Some(Bound::Attribute(other)) => known[&other],
        None => None,
    });
    let min = min.unwrap_or(f64::NEG_INFINITY);
    let max = max.unwrap_or(f64::INFINITY);
    if min.is_nan() || max.is_nan() {
        return f64::NAN;
    }
    clamp(value, min, max)
}

impl Component for Controller {
    const NAME: &str = "ugas.controller";
}

impl Controller {
    /// Moves what is due later by `length`, as if that time hadn't passed for it.
    pub fn shift(&mut self, length: Time) {
        for running in &mut self.running {
            running.start = running.start.after(length);
            running.end = running.end.map(|end| end.after(length));
        }
        for activation in &mut self.activations {
            activation.due = activation.due.after(length);
        }
    }

    /// `replaced` is the controller that the entity has. Its handles aren't given again.
    pub fn new(
        id: ControllerId,
        config: &Config,
        seed: u64,
        born: u64,
        replaced: Option<&Self>,
    ) -> Self {
        let mut controller = Self {
            config: id,
            base: config
                .attributes
                .iter()
                .map(|(id, a)| (*id, a.base))
                .collect(),
            running: vec![],
            waiting: vec![],
            last_handle: replaced.map_or(0, |r| r.last_handle),
            grants: vec![],
            last_grant: replaced.map_or(0, |r| r.last_grant),
            activations: vec![],
            stream: Pcg32::new(seed, 0),
            team: config.team,
            born,
        };
        for ability in &config.abilities {
            controller.grant(*ability, None);
        }
        controller
    }

    pub fn grant(&mut self, ability: AbilityGrant, source: Option<Handle>) -> GrantHandle {
        self.last_grant += 1;
        let handle = GrantHandle(self.last_grant);
        self.grants.push(Grant {
            handle,
            ability: ability.ability,
            level: ability.level,
            input: ability.input,
            source,
        });
        handle
    }

    pub fn next_handle(&mut self) -> Handle {
        self.last_handle += 1;
        Handle(self.last_handle)
    }

    /// The Current Value: the pipeline of UGAS §5.3, clamped.
    pub fn current(&self, content: &Content, id: AttributeId) -> Option<f64> {
        let mut known = Known::new();
        self.evaluate(content, vec![id], &mut known);
        known[&id]
    }

    /// Adds the Current Values of these attributes, and of all that their bounds lead to. Each one
    /// is evaluated once, after its bounds. No recursion: a chain of bounds can be long.
    fn evaluate(&self, content: &Content, mut open: Vec<AttributeId>, known: &mut Known) {
        while let Some(&id) = open.last() {
            if known.contains_key(&id) {
                open.pop();
                continue;
            }
            let bounds = self.bounds(content, id);
            let before = open.len();
            open.extend(referred(bounds).filter(|other| !known.contains_key(other)));
            if open.len() == before {
                let value = self.unclamped(content, id);
                known.insert(id, value.map(|value| clamped(value, bounds, known)));
            }
        }
    }

    /// The modifiers of all active effects on an attribute, in the order the effects became active.
    pub fn held<'a>(
        &'a self,
        content: &'a Content,
        id: AttributeId,
    ) -> impl Iterator<Item = Held<'a>> {
        self.running.iter().flat_map(move |running| {
            let effect = content.known(running.effect);
            let modifiers = effect.held().filter(move |m| m.attribute == id);
            modifiers.filter_map(move |modifier| {
                Some(Held {
                    running,
                    modifier,
                    // The application failed if there was none.
                    value: modifier.magnitude.at(content, running.level)?,
                    priority: effect.priority,
                })
            })
        })
    }

    pub fn unclamped(&self, content: &Content, id: AttributeId) -> Option<f64> {
        let mut flat = *self.base.get(&id)?;
        let mut factor = 1.0;
        let mut channels: Vec<(&str, f64)> = vec![];
        let mut post = 0.0;
        let mut replaced: Option<(i64, f64)> = None;
        for held in self.held(content, id) {
            let value = held.value;
            match (held.modifier.operation, &held.modifier.channel) {
                (Operation::Add, _) => flat += value,
                (Operation::AddPost, _) => post += value,
                (Operation::Multiply, None) => factor *= value,
                (Operation::Multiply, Some(channel)) => {
                    match channels.iter_mut().find(|(name, _)| name == channel) {
                        Some((_, bonus)) => *bonus += value - 1.0,
                        None => channels.push((channel, value - 1.0)),
                    }
                }
                // The last applied one wins a tie.
                (Operation::Override, _) => {
                    if replaced.is_none_or(|(priority, _)| held.priority >= priority) {
                        replaced = Some((held.priority, value));
                    }
                }
            }
        }
        let factor = channels
            .iter()
            .fold(factor, |product, (_, bonus)| product * (1.0 + bonus));
        Some(replaced.map_or(flat * factor + post, |(_, value)| value))
    }

    /// The bound that made `after` of `before`. `None` if they are the same number.
    pub fn clamp(
        &self,
        content: &Content,
        id: AttributeId,
        before: f64,
        after: f64,
    ) -> Option<Clamp> {
        let [min, max] = self.bounds(content, id);
        let number = |bound: Option<Bound>| match bound? {
            Bound::Value(value) => Some(value),
            Bound::Attribute(other) => self.current(content, other),
        };
        let is_max = match before.partial_cmp(&after) {
            Some(Ordering::Equal) => return None,
            Some(Ordering::Less) => false,
            // If the bounds cross, the minimum lowers a value too.
            Some(Ordering::Greater) => number(max) == Some(after),
            None if before.is_nan() => return None,
            None => number(max).is_some_and(f64::is_nan),
        };
        let (side, bound) = if is_max {
            (Side::Max, max)
        } else {
            (Side::Min, min)
        };
        let by = bound.and_then(|bound| match bound {
            Bound::Value(_) => None,
            Bound::Attribute(other) => Some(other),
        });
        let to = after;
        Some(Clamp { side, to, by })
    }

    /// `min` and `max`.
    fn bounds(&self, content: &Content, id: AttributeId) -> [Option<Bound>; 2] {
        content
            .controller(self.config)
            .and_then(|c| c.attributes.get(&id))
            .map_or([None, None], |def| [def.min, def.max])
    }

    /// What the effect's modifiers write in one execution.
    pub fn changes(&self, content: &Content, effect: &EffectDef, level: NonZeroU32) -> Vec<Change> {
        effect
            .written()
            .filter(|m| self.base.contains_key(&m.attribute))
            .filter_map(|m| {
                Some(Change {
                    attribute: m.attribute,
                    operation: m.operation,
                    magnitude: m.magnitude.at(content, level)?,
                })
            })
            .collect()
    }

    /// One write of the Base Values: clamp, all operations, clamp (UGAS §5.2). It skips attributes
    /// that the controller lacks.
    ///
    /// An infinity stands for a number beyond `f64`. To clamp or override it gives what UGAS asks
    /// for, but to calculate on with it doesn't: twice the largest number, halved, isn't infinite.
    ///
    /// # Errors
    /// Names the attribute that has no finite result. The caller drops this controller then.
    pub fn write(
        &mut self,
        content: &Content,
        mut changes: Vec<Change>,
    ) -> Result<(), AttributeId> {
        changes.retain(|change| self.base.contains_key(&change.attribute));
        self.clamp_base(content, &changes);
        for change in &changes {
            let base = self
                .base
                .get_mut(&change.attribute)
                .expect("filtered above");
            if change.operation != Operation::Override && !base.is_finite() {
                return Err(change.attribute);
            }
            *base = change.operation.write(*base, change.magnitude);
        }
        self.clamp_base(content, &changes);
        let mut written = changes.iter().map(|c| c.attribute);
        match written.find(|id| !self.base[id].is_finite()) {
            Some(id) => Err(id),
            None => Ok(()),
        }
    }

    /// Whether this cost leaves every attribute at its minimum or above, or at 0 if it has none.
    /// Nothing is clamped (UGAS §8.3). A random cost is what an activation would pay now. That takes
    /// its own stream from the controller, and the cost is the first to draw from it (UGAS §9.5).
    /// A predicting client skips the calculations it can't predict.
    pub fn affordable(
        &self,
        content: &Content,
        cost: &EffectDef,
        level: NonZeroU32,
        predicting: bool,
    ) -> bool {
        let has = |id| self.base.contains_key(&id);
        // Unlike an application, a cost must not name an attribute that the controller lacks.
        if !cost.modifiers.iter().all(|m| has(m.attribute))
            || !cost.has_magnitudes(content, level, has)
        {
            return false;
        }
        let mut changes = self.changes(content, cost, level);
        if !cost.calculations.is_empty() {
            // On a copy: a check draws nothing.
            let mut activation = self.stream.clone().derive();
            let mut stream = activation.derive();
            let calculations = cost.calculations.iter();
            for calculation in calculations.filter(|c| !predicting || c.predictable()) {
                changes.extend(calculation.execute(&mut stream));
            }
        }
        if !changes.iter().all(|c| has(c.attribute)) {
            return false;
        }
        let mut left = BTreeMap::new();
        for change in changes {
            let base = left
                .entry(change.attribute)
                .or_insert(self.base[&change.attribute]);
            *base = change.operation.write(*base, change.magnitude);
            if !base.is_finite() {
                return false;
            }
        }
        left.iter().all(|(id, value)| {
            let [min, _] = self.bounds(content, *id);
            let min = match min {
                None => 0.0,
                Some(Bound::Value(min)) => min,
                // It can be missing if the content changed before a load. Then it is no bound.
                Some(Bound::Attribute(other)) => self.current(content, other).unwrap_or(0.0),
            };
            *value >= min
        })
    }

    /// Bounds first, so that an attribute is clamped to what its bound is after the write.
    pub fn clamp_base(&mut self, content: &Content, changes: &[Change]) {
        let Some(config) = content.controller(self.config) else {
            return;
        };
        // What a bound leads to comes before it in the order. So nothing in here changes later.
        let mut known = Known::new();
        for id in &config.order {
            if changes.iter().any(|c| c.attribute == *id) {
                let bounds = self.bounds(content, *id);
                self.evaluate(content, referred(bounds).collect(), &mut known);
                let value = clamped(self.base[id], bounds, &known);
                self.base.insert(*id, value);
            }
        }
    }

    /// How often effects, abilities and the configuration give this tag. With `below`, tags under it count too.
    pub fn tag_count(&self, content: &Content, tag: TagId, below: bool) -> usize {
        let owned = content
            .controller(self.config)
            .map_or(&[][..], |c| &c.owned_tags);
        let granted = self
            .running
            .iter()
            .flat_map(|r| &content.known(r.effect).granted_tags);
        let active = self
            .activations
            .iter()
            .flat_map(|a| &content.granted(a.ability).owned_tags);
        owned
            .iter()
            .chain(granted)
            .chain(active)
            .filter(|t| t.id() == tag || (below && t.matches(tag)))
            .count()
    }

    /// How many active effects show this cue.
    pub fn cue_count(&self, content: &Content, cue: TagId) -> usize {
        self.running
            .iter()
            .filter(|r| content.known(r.effect).cues.iter().any(|c| c.id() == cue))
            .count()
    }
}
