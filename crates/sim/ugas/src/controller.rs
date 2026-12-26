use crate::content::{Bound, Config, Content, EffectDef, Modifier, Operation};
use crate::{AttributeId, ControllerId, EffectId, TagId, Time};
use kepler_ecs::Component;
use kepler_math::f64::clamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::num::NonZeroU32;

/// Names one application on one entity. An entity never gives the same handle twice, also not after it
/// got another controller.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Handle(pub(crate) u64);

/// An active effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Running {
    pub handle: Handle,
    pub effect: EffectId,
    pub level: NonZeroU32,
    /// Orders the active effects of all controllers by when they became active.
    pub rank: u64,
    pub start: Time,
    /// `None` for an infinite effect.
    pub end: Option<Time>,
    /// Without the one on application.
    pub executions: u64,
}

impl Running {
    /// When the next execution is due, if that is before the end or at it.
    pub fn next_execution(&self, effect: &EffectDef) -> Option<Time> {
        let period = effect.period?.seconds;
        let due = self
            .start
            .after(Time::periods(period, self.executions.saturating_add(1)));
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
}

impl Component for Controller {
    const NAME: &str = "ugas.controller";
}

impl Controller {
    /// `last_handle` is the one of the controller that this one replaces, or 0.
    pub fn new(id: ControllerId, config: &Config, last_handle: u64) -> Self {
        Self {
            config: id,
            base: config
                .attributes
                .iter()
                .map(|(id, a)| (*id, a.base))
                .collect(),
            running: vec![],
            waiting: vec![],
            last_handle,
        }
    }

    pub fn next_handle(&mut self) -> Handle {
        self.last_handle += 1;
        Handle(self.last_handle)
    }

    /// The Current Value: the pipeline of UGAS §5.3, clamped.
    pub fn current(&self, content: &Content, id: AttributeId) -> Option<f64> {
        let mut flat = *self.base.get(&id)?;
        let mut factor = 1.0;
        let mut channels: Vec<(&str, f64)> = vec![];
        let mut post = 0.0;
        let mut replaced: Option<(i64, f64)> = None;
        for instance in &self.running {
            let effect = content.known(instance.effect);
            for modifier in effect.held().filter(|m| m.attribute == id) {
                // The application failed if there was none.
                let Some(value) = modifier.magnitude.value() else {
                    continue;
                };
                match (modifier.operation, &modifier.channel) {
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
                        if replaced.is_none_or(|(priority, _)| effect.priority >= priority) {
                            replaced = Some((effect.priority, value));
                        }
                    }
                }
            }
        }
        let factor = channels
            .iter()
            .fold(factor, |product, (_, bonus)| product * (1.0 + bonus));
        let value = replaced.map_or(flat * factor + post, |(_, value)| value);
        Some(self.clamped(content, id, value))
    }

    /// `min` wins if the bounds cross. NaN if a bound is NaN: there is no telling where it lies.
    fn clamped(&self, content: &Content, id: AttributeId, value: f64) -> f64 {
        let Some(def) = content
            .controller(self.config)
            .and_then(|c| c.attributes.get(&id))
        else {
            return value;
        };
        let resolve = |bound: Option<Bound>| match bound {
            Some(Bound::Value(value)) => Some(value),
            Some(Bound::Attribute(other)) => self.current(content, other),
            None => None,
        };
        let min = resolve(def.min).unwrap_or(f64::NEG_INFINITY);
        let max = resolve(def.max).unwrap_or(f64::INFINITY);
        if min.is_nan() || max.is_nan() {
            return f64::NAN;
        }
        clamp(value, min, max)
    }

    /// One execution. It is one write of the Base Values: clamp, all operations, clamp (UGAS §5.2).
    ///
    /// An infinity stands for a number beyond `f64`. To clamp or override it gives what UGAS asks
    /// for, but to calculate on with it doesn't: twice the largest number, halved, isn't infinite.
    ///
    /// # Errors
    /// Names the attribute that has no finite result. The caller drops this controller then.
    pub fn execute(&mut self, content: &Content, effect: &EffectDef) -> Result<(), AttributeId> {
        let writes: Vec<(&Modifier, f64)> = effect
            .written()
            .filter(|m| self.base.contains_key(&m.attribute))
            .filter_map(|m| Some((m, m.magnitude.value()?)))
            .collect();
        self.clamp_base(content, &writes);
        for (modifier, value) in &writes {
            let base = self
                .base
                .get_mut(&modifier.attribute)
                .expect("filtered above");
            if modifier.operation != Operation::Override && !base.is_finite() {
                return Err(modifier.attribute);
            }
            match modifier.operation {
                Operation::Add | Operation::AddPost => *base += value,
                Operation::Multiply => *base *= value,
                Operation::Override => *base = *value,
            }
        }
        self.clamp_base(content, &writes);
        let mut written = writes.iter().map(|(m, _)| m.attribute);
        match written.find(|id| !self.base[id].is_finite()) {
            Some(id) => Err(id),
            None => Ok(()),
        }
    }

    /// Bounds first, so that an attribute is clamped to what its bound is after the write.
    fn clamp_base(&mut self, content: &Content, writes: &[(&Modifier, f64)]) {
        let Some(config) = content.controller(self.config) else {
            return;
        };
        for id in &config.order {
            if writes.iter().any(|(m, _)| m.attribute == *id) {
                let value = self.clamped(content, *id, self.base[id]);
                self.base.insert(*id, value);
            }
        }
    }

    /// How often effects and the configuration give this tag. With `below`, tags under it count too.
    pub fn tag_count(&self, content: &Content, tag: TagId, below: bool) -> usize {
        let owned = content
            .controller(self.config)
            .map_or(&[][..], |c| &c.owned_tags);
        let granted = self
            .running
            .iter()
            .flat_map(|r| &content.known(r.effect).granted_tags);
        owned
            .iter()
            .chain(granted)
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
