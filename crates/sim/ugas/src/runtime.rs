use crate::ability::{AbilityEvent, Anchor};
use crate::content::{
    AbilityGrant, Content, Duration, ExecutionPolicy, Operation, OverflowPolicy, Task,
};
use crate::controller::{Controller, Grant, GrantHandle, Handle, Running, Source, Waiting};
use crate::prediction::{Predictor, held, is_held};
use crate::trace::{AppliedBy, Clamp, Noted, Notes};
use crate::validation::Attempts;
use crate::{AbilityId, AttributeId, ControllerId, EffectId, InputId, TagId, TeamId, Time};
use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Column, Entity, Part, Resource, World};
use kepler_math::Pcg32;
use serde::{Deserialize, Serialize};
use std::cell::{Ref, RefMut};
use std::collections::BTreeMap;
use std::fmt;
use std::num::NonZeroU32;
use std::sync::Arc;

const CONTENT: &str = "ugas.content";

/// What isn't state: a snapshot and a hash hold nothing of it.
struct Loaded {
    content: Arc<Content>,
    /// No tick depends on them, see [`trace`](crate::trace()).
    notes: Notes,
    /// The world keeps the attempts of [`validation`](crate::validation). The content and the
    /// calls of the game decide it, the same in every world of the game, so no snapshot holds it.
    attempts: bool,
    /// The world has [`prediction`](crate::prediction), so some owners may be held at their
    /// baseline. It is decided as `attempts` is.
    predicts: bool,
}

impl Part for Loaded {
    fn save(&self, _: &mut Writer) -> Result<(), CodecError> {
        Ok(())
    }
    fn load(&mut self, _: &mut Reader<'_>) -> Result<(), CodecError> {
        Ok(())
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Clock {
    pub now: Time,
    pub last_rank: u64,
}

impl Resource for Clock {
    const NAME: &str = "ugas.clock";
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CueKind {
    Execute,
    Add,
    Remove,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EventKind {
    /// It became active, or an instant effect was applied.
    Applied,
    /// A periodic execution.
    Executed,
    Expired,
    Removed,
    Merged,
    Queued,
    Refreshed,
    /// An effect that a task applies, or another effect when it expires. It changed nothing, and its
    /// handle names nothing. A call to [`apply`] gets its error back instead.
    Rejected(Rejected),
    /// Comes right after the event that causes it.
    Cue {
        kind: CueKind,
        tag: TagId,
    },
}

/// Something that happened to an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: Time,
    pub target: Entity,
    pub effect: EffectId,
    pub handle: Handle,
    pub level: NonZeroU32,
    pub kind: EventKind,
}

/// The events of the last tick, in the order they happened.
#[derive(Default, Serialize, Deserialize)]
pub struct Events {
    pub(crate) effects: Vec<Event>,
    pub(crate) abilities: Vec<AbilityEvent>,
}

impl Events {
    #[must_use]
    pub fn as_slice(&self) -> &[Event] {
        &self.effects
    }

    /// Those of abilities.
    #[must_use]
    pub fn abilities(&self) -> &[AbilityEvent] {
        &self.abilities
    }

    /// Takes the events out, for a caller that moves the clock itself.
    pub fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.effects)
    }

    /// As [`take`](Self::take), for those of abilities.
    pub fn take_abilities(&mut self) -> Vec<AbilityEvent> {
        std::mem::take(&mut self.abilities)
    }
}

impl Resource for Events {
    const NAME: &str = "ugas.events";
}

/// What to apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EffectSpec {
    pub effect: EffectId,
    pub level: NonZeroU32,
}

impl EffectSpec {
    /// At level 1.
    #[must_use]
    pub fn new(effect: EffectId) -> Self {
        Self {
            effect,
            level: NonZeroU32::MIN,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// An instance became active, or an instant effect was applied.
    Applied,
    /// The instance that was there goes on.
    Merged,
    Queued,
    /// The instances that were there last longer.
    Refreshed,
}

/// An application that worked, and the instance it refers to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Application {
    pub outcome: Outcome,
    pub handle: Handle,
}

/// Why an application failed. It changed nothing but the entity's random stream: an effect with
/// calculations draws its own stream from that before any test (UGAS §9.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Rejected {
    UnknownEffect,
    /// The entity is gone or has no controller.
    NoController,
    MissingTag,
    BlockedTag,
    /// A magnitude or the duration has no usable value.
    Magnitude,
    AtCap,
    Overflow(Overflow),
    /// The clock doesn't tell the executions of the period apart now (UGAS §9.1 test 6): it is
    /// shorter than [`Time::MIN_PERIOD`], or the clock has stopped.
    Period,
}

impl fmt::Display for Rejected {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::UnknownEffect => "the content has no such effect",
            Self::NoController => "the target has no controller",
            Self::MissingTag => "the target lacks a required tag",
            Self::BlockedTag => "the target has a tag that blocks the effect",
            Self::Magnitude => "a magnitude or the duration has no usable value",
            Self::AtCap => "the target has the most instances it may have",
            Self::Overflow(overflow) => return overflow.fmt(f),
            Self::Period => "the clock can't tell the executions of the period apart",
        })
    }
}

impl std::error::Error for Rejected {}

/// An execution would write a Base Value that isn't a finite number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overflow {
    pub target: Entity,
    pub effect: EffectId,
    pub attribute: AttributeId,
}

impl fmt::Display for Overflow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "a Base Value would not be finite: {self:?}")
    }
}

impl std::error::Error for Overflow {}

impl From<Overflow> for Rejected {
    fn from(overflow: Overflow) -> Self {
        Self::Overflow(overflow)
    }
}

/// State refers to something that the content doesn't have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingContent {
    Controller(ControllerId),
    Effect(EffectId),
    /// The effect changed: an active instance needs a number that has no value any more, or a random
    /// stream that the state doesn't have.
    Values(EffectId),
    /// The attributes of the configuration changed.
    Attributes(ControllerId),
    Ability(AbilityId),
    /// The tasks of the ability changed: one that runs doesn't wait where the state says.
    Tasks(AbilityId),
    /// The name of an input.
    Input(InputId),
}

impl fmt::Display for MissingContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the content lacks {self:?}")
    }
}

impl std::error::Error for MissingContent {}

/// Everything of UGAS in a world, borrowed for one call.
pub(crate) struct Runtime<'w> {
    pub content: Arc<Content>,
    pub clock: RefMut<'w, Clock>,
    pub events: RefMut<'w, Events>,
    pub controllers: RefMut<'w, Column<Controller>>,
    pub anchors: Ref<'w, Column<Anchor>>,
    pub notes: Ref<'w, Notes>,
    /// During a replay of predictions, the one entity that may change (UGAS §13.8.5).
    pub only: Option<Entity>,
    /// `None` if the world keeps no attempts: then none is pending.
    pub attempts: Option<RefMut<'w, Column<Attempts>>>,
    /// In [`advance`] and [`settle`] of a world with [`prediction`](crate::prediction): an owner
    /// that a client holds at its baseline doesn't change (UGAS §13.8.2).
    pub predictors: Option<Ref<'w, Column<Predictor>>>,
    /// The attempt order (UGAS §8.6) of the activation that commits next, if it was pending.
    pub committing: Option<u64>,
    /// While a client predicts or replays the abilities of this owner: what they apply to another
    /// entity is an overlay, and no effect of theirs grants abilities (UGAS §13.7, §13.8.4).
    pub speculating: Option<Entity>,
    /// The applications to other entities that the abilities of [`Runtime::speculating`] made, in
    /// order: the grant, the target and the effect.
    pub overlays: Vec<(GrantHandle, Entity, EffectSpec)>,
    /// Set when [`Runtime::speculating`] runs a calculation that isn't predictable: the node that ran
    /// it is unwound (UGAS §13.4).
    pub unpredictable: bool,
}

pub(crate) fn content(world: &World) -> Arc<Content> {
    world.part::<Loaded>(CONTENT).content.clone()
}

/// Whether the world keeps the attempts of [`validation`](crate::validation).
pub(crate) fn keeps_attempts(world: &World) -> bool {
    world.part::<Loaded>(CONTENT).attempts
}

/// Whether the world has [`prediction`](crate::prediction).
pub(crate) fn predicts(world: &World) -> bool {
    world.part::<Loaded>(CONTENT).predicts
}

/// Marks the world as one with [`prediction`](crate::prediction).
pub(crate) fn mark_predicts(world: &World) {
    world.part_mut::<Loaded>(CONTENT).predicts = true;
}

/// Makes the world keep attempts, once.
pub(crate) fn keep_attempts(world: &mut World) {
    if !keeps_attempts(world) {
        world.register::<Attempts>();
        world.part_mut::<Loaded>(CONTENT).attempts = true;
    }
}

pub(crate) fn notes(world: &World) -> Ref<'_, Notes> {
    Ref::map(world.part::<Loaded>(CONTENT), |loaded| &loaded.notes)
}

/// The content that a world was [installed](install) with.
///
/// # Panics
/// If the world has no UGAS.
#[must_use]
pub fn content_of(world: &World) -> Arc<Content> {
    content(world)
}

/// The events to come, in the order of UGAS §9.3 rule 4 and §10.7 rule 8: by time, then waits before
/// executions before expiries, then by when the wait began or the instance became active. The rank is
/// different for each wait and each instance.
type Queue = BTreeMap<(Time, Due, u64), Entity>;

/// What an ability or an effect does next on its own.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    /// An ability goes on.
    Wait,
    Execution,
    Expiry,
}

impl<'w> Runtime<'w> {
    pub fn new(world: &'w World) -> Self {
        // One lookup of the part, not three: each call that changes UGAS pays for it.
        let loaded = world.part::<Loaded>(CONTENT);
        let content = loaded.content.clone();
        let keeps_attempts = loaded.attempts;
        Self {
            content,
            clock: world.resource_mut(),
            events: world.resource_mut(),
            controllers: world.write(),
            anchors: world.read(),
            notes: Ref::map(loaded, |loaded| &loaded.notes),
            only: None,
            attempts: keeps_attempts.then(|| world.write()),
            committing: None,
            predictors: None,
            speculating: None,
            overlays: vec![],
            unpredictable: false,
        }
    }

    /// As [`Runtime::new`], with the owners that a client holds: see [`Runtime::predictors`].
    fn holding(world: &'w World) -> Self {
        Self {
            predictors: crate::prediction::predictors(world),
            ..Self::new(world)
        }
    }

    /// Whether a call may change this entity now, and what is due on it runs. A held owner shows its
    /// baseline, so not even another entity's ability changes it.
    pub fn may_change(&self, target: Entity) -> bool {
        self.only.is_none_or(|only| only == target)
            && !self.predictors.as_ref().is_some_and(|p| is_held(p, target))
    }

    /// Whether the client of a predicting owner runs this, in a prediction, a replay or its own
    /// steps: then the authority's rules for it don't run here (UGAS §13.7).
    pub fn is_client_of(&self, owner: Entity) -> bool {
        self.speculating == Some(owner)
            || self
                .predictors
                .as_ref()
                .is_some_and(|p| p.get(owner).is_some())
    }

    /// The controller of an entity that is known to have one.
    pub fn on(&mut self, target: Entity) -> &mut Controller {
        self.controllers
            .get_mut(target)
            .expect("checked by the caller")
    }

    /// An instance that is known to be active.
    fn running(&mut self, target: Entity, handle: Handle) -> &mut Running {
        let mut running = self.on(target).running.iter_mut();
        running
            .find(|r| r.handle == handle)
            .expect("checked by the caller")
    }

    /// Does something to one entity, and to no other. If it fails, it has changed nothing.
    pub fn attempt<T, E>(
        &mut self,
        target: Entity,
        act: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let controller = self.controllers.get(target).cloned();
        let attempts = self.attempts.as_ref().and_then(|a| a.get(target)).cloned();
        let (now, last_rank) = (self.clock.now, self.clock.last_rank);
        let effects = self.events.effects.len();
        let abilities = self.events.abilities.len();
        let notes = self.notes.count();
        let result = act(self);
        if let (Err(_), Some(controller)) = (&result, controller) {
            *self.on(target) = controller;
            // Removing an effect can end the attempts of the grants it holds.
            if let (Some(column), Some(attempts)) = (self.attempts.as_mut(), attempts) {
                *column.get_mut(target).expect("no call removes them") = attempts;
            }
            self.clock.now = now;
            self.clock.last_rank = last_rank;
            self.events.effects.truncate(effects);
            self.events.abilities.truncate(abilities);
            self.notes.truncate(notes);
        }
        result
    }

    /// `activation` is the stream of the ability that applies the effect. Without one, the effect gets
    /// its own stream from the target.
    pub fn apply(
        &mut self,
        target: Entity,
        spec: EffectSpec,
        source: Source,
        by: AppliedBy,
        activation: Option<&mut Pcg32>,
    ) -> Result<Application, Rejected> {
        let content = self.content.clone();
        let effect = content.effect(spec.effect).ok_or(Rejected::UnknownEffect)?;
        let gc = self
            .controllers
            .get_mut(target)
            .ok_or(Rejected::NoController)?;
        // Before the tests, so an application that fails has drawn it too.
        let stream = (!effect.calculations.is_empty())
            .then(|| activation.unwrap_or(&mut gc.stream).derive());
        self.attempt(target, |runtime| {
            let application = runtime.make(target, spec, source, by, stream)?;
            runtime.remove_matching(target, spec.effect)?;
            Ok(application)
        })
    }

    /// The application itself. Call it in an [`attempt`](Self::attempt), as all below that can fail.
    fn make(
        &mut self,
        target: Entity,
        spec: EffectSpec,
        source: Source,
        by: AppliedBy,
        mut stream: Option<Pcg32>,
    ) -> Result<Application, Rejected> {
        let content = self.content.clone();
        let effect = content.known(spec.effect);
        let now = self.clock.now;
        let gc = self.on(target);

        // The tests, in the order of UGAS §9.1.
        let has = |tag: &TagId| gc.tag_count(&content, *tag, true) > 0;
        if !effect.required_tags.iter().all(has) {
            return Err(Rejected::MissingTag);
        }
        if effect.blocked_tags.iter().any(has) {
            return Err(Rejected::BlockedTag);
        }
        let duration = match &effect.duration {
            Duration::HasDuration(length) => Some(
                length
                    .at(&content, spec.level)
                    .and_then(Time::duration)
                    .ok_or(Rejected::Magnitude)?,
            ),
            Duration::Instant | Duration::Infinite => None,
        };
        if !effect.has_magnitudes(&content, spec.level, |id| gc.base.contains_key(&id)) {
            return Err(Rejected::Magnitude);
        }
        // Test 6. Before a merge too: what the clock can't run must not go on either.
        if effect.period.is_some_and(|p| !now.tells_apart(p.seconds)) {
            return Err(Rejected::Period);
        }

        if effect.duration == Duration::Instant {
            let handle = gc.next_handle();
            self.notes.add(target, Noted::Applied { handle, by });
            self.write(target, spec, handle, stream.as_mut())?;
            self.emit(target, spec, handle, EventKind::Applied);
            self.execute_cues(target, spec, handle);
            return Ok(Application {
                outcome: Outcome::Applied,
                handle,
            });
        }

        let longer = |running: &Running| match (running.end, duration) {
            (Some(end), Some(duration)) => {
                Some(end.max(effect.end(running.start, running.age, now.after(duration))))
            }
            _ => None,
        };
        // The oldest one first.
        let instances: Vec<Handle> = gc
            .running
            .iter()
            .filter(|r| r.effect == spec.effect)
            .map(|r| r.handle)
            .chain(
                gc.waiting
                    .iter()
                    .filter(|w| w.effect == spec.effect)
                    .map(|w| w.handle),
            )
            .collect();
        let first = instances.first().copied();

        if let (ExecutionPolicy::RunInMerge, Some(handle)) = (effect.execution_policy, first) {
            for merged in gc.running.iter_mut().filter(|r| r.handle == handle) {
                merged.end = longer(merged);
                merged.level = spec.level;
                merged.source = source;
            }
            self.notes.add(target, Noted::Applied { handle, by });
            self.emit(target, spec, handle, EventKind::Merged);
            return Ok(Application {
                outcome: Outcome::Merged,
                handle,
            });
        }

        let at_cap = effect
            .max_instances
            .is_some_and(|cap| instances.len() >= cap as usize);
        let mut replaced = None;
        if let (true, Some(oldest)) = (at_cap, first) {
            match effect.overflow_policy {
                OverflowPolicy::Reject => return Err(Rejected::AtCap),
                OverflowPolicy::RefreshDuration => {
                    for running in gc.running.iter_mut().filter(|r| r.effect == spec.effect) {
                        running.end = longer(running);
                    }
                    self.emit(target, spec, oldest, EventKind::Refreshed);
                    return Ok(Application {
                        outcome: Outcome::Refreshed,
                        handle: oldest,
                    });
                }
                OverflowPolicy::ReplaceOldest => replaced = Some(oldest),
            }
        }

        let handle = gc.next_handle();
        self.notes.add(target, Noted::Applied { handle, by });
        let gc = self.on(target);
        let instance = Waiting {
            handle,
            effect: spec.effect,
            level: spec.level,
            duration,
            stream,
            source,
        };
        let outcome =
            if effect.execution_policy == ExecutionPolicy::RunInSequence && first.is_some() {
                gc.waiting.push(instance);
                self.emit(target, spec, handle, EventKind::Queued);
                Outcome::Queued
            } else {
                self.start(target, instance)?;
                Outcome::Applied
            };
        // After the start, so that no tag and no cue is gone in between.
        if let Some(oldest) = replaced {
            self.remove(target, oldest)?;
        }
        Ok(Application { outcome, handle })
    }

    fn start(&mut self, target: Entity, instance: Waiting) -> Result<(), Overflow> {
        let content = self.content.clone();
        let effect = content.known(instance.effect);
        let now = self.clock.now;
        self.clock.last_rank += 1;
        let rank = self.clock.last_rank;
        let spec = EffectSpec {
            effect: instance.effect,
            level: instance.level,
        };
        // A client's effect grants none, also one that a prediction left to start later: the
        // authority does, and its State brings them (UGAS §13.7).
        let grants = !self.is_client_of(target);
        let gc = self.on(target);
        gc.running.push(Running {
            handle: instance.handle,
            effect: instance.effect,
            level: instance.level,
            rank,
            start: now,
            age: Time::ZERO,
            end: instance
                .duration
                .map(|length| effect.end(now, Time::ZERO, now.after(length))),
            executions: 0,
            stream: instance.stream,
            source: instance.source,
            ending: false,
        });
        if grants {
            for ability in &effect.granted_abilities {
                gc.grant(*ability, Some(instance.handle));
            }
        }
        self.emit(target, spec, instance.handle, EventKind::Applied);
        for cue in &effect.cues {
            if self.on(target).cue_count(&content, cue.id()) == 1 {
                self.cue(target, spec, instance.handle, CueKind::Add, cue.id());
            }
        }
        if effect.period.is_some_and(|p| p.execute_on_application) {
            self.execute(target, spec, instance.handle)?;
        }
        Ok(())
    }

    /// One execution of a periodic effect.
    fn execute(
        &mut self,
        target: Entity,
        spec: EffectSpec,
        handle: Handle,
    ) -> Result<(), Overflow> {
        let mut stream = self.running(target, handle).stream.take();
        self.write(target, spec, handle, stream.as_mut())?;
        self.running(target, handle).stream = stream;
        self.emit(target, spec, handle, EventKind::Executed);
        self.execute_cues(target, spec, handle);
        Ok(())
    }

    fn write(
        &mut self,
        target: Entity,
        spec: EffectSpec,
        handle: Handle,
        stream: Option<&mut Pcg32>,
    ) -> Result<(), Overflow> {
        let content = self.content.clone();
        let effect = content.known(spec.effect);
        // Not `on`, which would borrow the notes too.
        let gc = self.controllers.get_mut(target);
        let gc = gc.expect("checked by the caller");
        let mut changes = gc.changes(&content, effect, spec.level);
        if let Some(stream) = stream {
            for calculation in &effect.calculations {
                self.unpredictable |= self.speculating.is_some() && !calculation.predictable();
                changes.extend(calculation.execute(stream));
            }
        }
        let before = self.notes.if_taken(|| (gc.clone(), changes.clone()));
        gc.write(&content, changes).map_err(|attribute| Overflow {
            target,
            effect: spec.effect,
            attribute,
        })?;
        if let Some((before, changes)) = before {
            self.note_writes(target, before, &changes, (handle, spec.effect, spec.level));
        }
        Ok(())
    }

    /// Removes what an application of this effect removes, after it was made: other effects, those
    /// that wait first, so that none of them starts (UGAS §9.1).
    fn remove_matching(&mut self, target: Entity, applied: EffectId) -> Result<(), Overflow> {
        let content = self.content.clone();
        let tags = &content.known(applied).remove_effects_with;
        if tags.is_empty() {
            return Ok(());
        }
        let gc = self.on(target);
        let waiting = gc.waiting.iter().map(|w| (w.effect, w.handle));
        let running = gc.running.iter().map(|r| (r.effect, r.handle));
        let matching: Vec<Handle> = waiting
            .chain(running)
            .filter(|(effect, _)| *effect != applied && content.known(*effect).has_one_of(tags))
            .map(|(_, handle)| handle)
            .collect();
        for handle in matching {
            self.remove(target, handle)?;
        }
        Ok(())
    }

    /// `false` if there is no such instance.
    pub fn remove(&mut self, target: Entity, handle: Handle) -> Result<bool, Overflow> {
        let Some(gc) = self.controllers.get_mut(target) else {
            return Ok(false);
        };
        if let Some(position) = gc.waiting.iter().position(|w| w.handle == handle) {
            let waiting = gc.waiting.remove(position);
            let spec = EffectSpec {
                effect: waiting.effect,
                level: waiting.level,
            };
            self.emit(target, spec, handle, EventKind::Removed);
            return Ok(true);
        }
        let ended = self.end(target, handle, EventKind::Removed)?;
        Ok(ended.is_some())
    }

    /// Ends an active instance and starts the one that waits for it: first the abilities that it
    /// granted, which still have its tags, then the instance (UGAS §9.8 rule 4). `None` if there is no
    /// such instance, or if it is ending already.
    fn end(
        &mut self,
        target: Entity,
        handle: Handle,
        kind: EventKind,
    ) -> Result<Option<(EffectSpec, Source)>, Overflow> {
        let content = self.content.clone();
        let gc = self.on(target);
        let mut running = gc.running.iter_mut();
        let Some(instance) = running.find(|r| r.handle == handle && !r.ending) else {
            return Ok(None);
        };
        instance.ending = true;
        let held = gc.grants.iter().filter(|g| g.source == Some(handle));
        let held: Vec<GrantHandle> = held.map(|g| g.handle).collect();
        self.end_attempts(target, &held);

        let gc = self.on(target);
        let position = gc.running.iter().position(|r| r.handle == handle);
        let ended = gc
            .running
            .remove(position.expect("only this call removes it"));
        gc.grants.retain(|grant| grant.source != Some(handle));
        let next = gc
            .waiting
            .iter()
            .position(|w| w.effect == ended.effect)
            .map(|position| gc.waiting.remove(position));
        let spec = EffectSpec {
            effect: ended.effect,
            level: ended.level,
        };
        self.emit(target, spec, handle, kind);
        for cue in &content.known(ended.effect).cues {
            if self.on(target).cue_count(&content, cue.id()) == 0 {
                self.cue(target, spec, handle, CueKind::Remove, cue.id());
            }
        }
        if let Some(next) = next {
            self.start(target, next)?;
        }
        Ok(Some((spec, ended.source)))
    }

    pub fn emit(&mut self, target: Entity, spec: EffectSpec, handle: Handle, kind: EventKind) {
        self.events.effects.push(Event {
            at: self.clock.now,
            target,
            effect: spec.effect,
            handle,
            level: spec.level,
            kind,
        });
    }

    fn cue(&mut self, target: Entity, spec: EffectSpec, handle: Handle, kind: CueKind, tag: TagId) {
        self.emit(target, spec, handle, EventKind::Cue { kind, tag });
    }

    fn execute_cues(&mut self, target: Entity, spec: EffectSpec, handle: Handle) {
        let content = self.content.clone();
        for cue in &content.known(spec.effect).cues {
            self.cue(target, spec, handle, CueKind::Execute, cue.id());
        }
    }

    /// Adds the next event of each ability and each instance of an entity, if it is due.
    fn enqueue(&self, target: Entity, is_due: impl Fn(Time) -> bool, queue: &mut Queue) {
        let Some(gc) = self.controllers.get(target) else {
            return;
        };
        let waits = gc.activations.iter().map(|a| (a.due, Due::Wait, a.rank));
        let effects = gc.running.iter().filter_map(|running| {
            let (at, due) = self.next(running)?;
            Some((at, due, running.rank))
        });
        let events = waits.chain(effects);
        queue.extend(
            events
                .filter(|(at, ..)| *at < Time::MAX && is_due(*at))
                .map(|event| (event, target)),
        );
    }

    fn next(&self, running: &Running) -> Option<(Time, Due)> {
        next(&self.content, running)
    }

    /// Processes what is due while `is_due` says so, on all controllers together. If one fails, those
    /// before it have happened.
    pub fn run(&mut self, is_due: impl Fn(Time) -> bool) -> Result<(), Overflow> {
        let mut queue = Queue::new();
        let entities: Vec<Entity> = self.controllers.iter().map(|(entity, _)| entity).collect();
        for entity in entities.into_iter().filter(|e| self.may_change(*e)) {
            self.enqueue(entity, &is_due, &mut queue);
        }
        while let Some(((at, due, rank), target)) = queue.pop_first() {
            // What happened since may have ended the ability or the instance, or moved its end.
            let gc = self.on(target);
            if due == Due::Wait {
                let mut waits = gc.activations.iter();
                let Some(grant) = waits.find(|a| a.rank == rank).map(|a| a.grant) else {
                    continue;
                };
                self.clock.now = at;
                for changed in self.wake(target, grant) {
                    if self.may_change(changed) {
                        self.enqueue(changed, &is_due, &mut queue);
                    }
                }
                continue;
            }
            let instance = gc.running.iter().find(|r| r.rank == rank).cloned();
            let Some(instance) = instance.filter(|r| self.next(r) == Some((at, due))) else {
                continue;
            };
            self.attempt(target, |runtime| {
                runtime.happen(at, due, target, instance.handle)
            })?;
            // An event of an effect changes nothing but its own entity.
            self.enqueue(target, &is_due, &mut queue);
        }
        Ok(())
    }

    fn happen(
        &mut self,
        at: Time,
        due: Due,
        target: Entity,
        handle: Handle,
    ) -> Result<(), Overflow> {
        self.clock.now = at;
        match due {
            Due::Execution => {
                let running = self.running(target, handle);
                running.executions += 1;
                let spec = EffectSpec {
                    effect: running.effect,
                    level: running.level,
                };
                self.execute(target, spec, handle)
            }
            Due::Expiry => {
                if let Some((expired, source)) = self.end(target, handle, EventKind::Expired)? {
                    self.follow_up(target, handle, expired, source);
                }
                Ok(())
            }
            Due::Wait => unreachable!("`run` handles it"),
        }
    }

    /// Applies the expiration effects of an instance that expired. One that fails stops no other
    /// (UGAS §9.2).
    fn follow_up(&mut self, target: Entity, handle: Handle, expired: EffectSpec, source: Source) {
        // A client applies none: the authority does, and its State brings them (UGAS §13.7).
        if self.is_client_of(target) {
            return;
        }
        let content = self.content.clone();
        let by = AppliedBy::Expiry {
            handle,
            effect: expired.effect,
        };
        for effect in &content.known(expired.effect).expiration_effects {
            let spec = EffectSpec {
                effect: *effect,
                level: expired.level,
            };
            if let Err(why) = self.apply(target, spec, source, by, None) {
                self.emit(target, spec, Handle(0), EventKind::Rejected(why));
            }
        }
    }
}

/// Adds UGAS to a world. A world that loads a snapshot needs this first.
///
/// # Panics
/// If it was added before.
pub fn install(world: &mut World, content: Arc<Content>) {
    let notes = Notes::default();
    let awaits = content.awaits_validation();
    let attempts = false;
    world.add_part(
        CONTENT,
        Loaded {
            content,
            notes,
            attempts,
            predicts: false,
        },
    );
    world.register::<Controller>();
    world.register::<Anchor>();
    world.set_resource(Clock::default());
    world.set_resource(Events::default());
    // Only then, so a world of other content has the state it always had.
    if awaits {
        keep_attempts(world);
    }
}

/// What an active effect does next on its own, and when.
fn next(content: &Content, running: &Running) -> Option<(Time, Due)> {
    match running.next_execution(content.known(running.effect)) {
        Some(at) => Some((at, Due::Execution)),
        None => Some((running.end?, Due::Expiry)),
    }
}

/// Why [`check`] refuses a state. `Expected`, `Overdue` and `Window` are what UGAS calls `clock-mismatch` (§14.4.1):
/// the times of the state don't fit its clock, and the next tick would catch up without bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unfit {
    Missing(MissingContent),
    /// The clock isn't at the expected time that the caller gave (UGAS §14.6).
    Expected {
        clock: Time,
        expected: Time,
    },
    /// Something on the entity is due before the clock: a wait, an execution or an end. Or an
    /// instance has executions due at its start that it hasn't done, so they all fall at one instant.
    Overdue {
        entity: Entity,
        at: Time,
    },
    /// The clock doesn't tell the executions of an active or waiting effect of the entity apart: its
    /// period is too short, or the clock has stopped (UGAS §14.3.3).
    Window {
        entity: Entity,
        effect: EffectId,
    },
    /// An active effect or an ability of the entity is in the middle of ending, which no state is
    /// between two calls. An effect stuck there would expire again and again at one instant.
    Ending {
        entity: Entity,
    },
}

impl fmt::Display for Unfit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(missing) => missing.fmt(f),
            Self::Expected { clock, expected } => write!(
                f,
                "the UGAS clock is at {} s, not at the expected {} s",
                clock.seconds(),
                expected.seconds()
            ),
            Self::Overdue { entity, at } => write!(
                f,
                "{entity:?} has something due at {} s, that the UGAS clock has passed",
                at.seconds()
            ),
            Self::Window { entity, effect } => write!(
                f,
                "the UGAS clock can't tell the executions of {effect:?} on {entity:?} apart"
            ),
            Self::Ending { entity } => write!(
                f,
                "{entity:?} has an effect or an ability that is ending, which no saved state has"
            ),
        }
    }
}

impl std::error::Error for Unfit {}

impl From<MissingContent> for Unfit {
    fn from(missing: MissingContent) -> Self {
        Self::Missing(missing)
    }
}

/// Whether the content has everything that the state refers to, and whether a tick can run on the
/// state in bounded time. Call it after loading a snapshot: the other functions panic if an effect
/// is gone, and the bytes may come from outside. A capture never writes a state that fails.
///
/// `expected` is where the clock must be, if the caller keeps its own count of time, such as a world
/// that [`tick`] runs on: `Time::from_ticks(world.tick())`. The next tick catches up from the clock
/// to the end of the tick, so a clock far behind would stall it (UGAS §14.6).
///
/// # Errors
/// Names the first definition that is missing, or the first time that doesn't fit the clock.
pub fn check(world: &World, expected: Option<Time>) -> Result<(), Unfit> {
    check_content(world)?;
    let now = world.resource::<Clock>().now;
    if let Some(expected) = expected.filter(|expected| *expected != now) {
        return Err(Unfit::Expected {
            clock: now,
            expected,
        });
    }
    let content = content(world);
    for (entity, gc) in world.read::<Controller>().iter() {
        // Only `end` and `cancel` set it, on what they remove before they return.
        let ending = gc.running.iter().map(|r| r.ending);
        if ending
            .chain(gc.activations.iter().map(|a| a.ending))
            .any(|e| e)
        {
            return Err(Unfit::Ending { entity });
        }
        let running = gc.running.iter().map(|r| r.effect);
        let effects = running.chain(gc.waiting.iter().map(|w| w.effect));
        let period = |effect| content.known(effect).period.map(|p| p.seconds);
        let mut effects = effects.filter(|e| period(*e).is_some_and(|p| !now.tells_apart(p)));
        if let Some(effect) = effects.next() {
            return Err(Unfit::Window { entity, effect });
        }
        // After each call, nothing is due before the clock: `advance` and `settle` process it.
        let waits = gc.activations.iter().map(|a| a.due);
        let effects = gc
            .running
            .iter()
            .filter_map(|r| next(&content, r).map(|n| n.0));
        if let Some(at) = waits.chain(effects).find(|at| *at < now) {
            return Err(Unfit::Overdue { entity, at });
        }
        // The executions before the start are done: it is when a load put the instance on this
        // clock. A `periodElapsed` just below the period may round up to it, so one may be due then.
        for running in &gc.running {
            let Some(schedule) = running.schedule(content.known(running.effect)) else {
                continue;
            };
            if Time::periods(schedule.period, running.executions.saturating_add(1)) < running.age {
                return Err(Unfit::Overdue {
                    entity,
                    at: running.start,
                });
            }
        }
    }
    Ok(())
}

fn check_content(world: &World) -> Result<(), MissingContent> {
    let content = content(world);
    for (_, gc) in world.read::<Controller>().iter() {
        if content.controller(gc.config).is_none() {
            return Err(MissingContent::Controller(gc.config));
        }
        let granted = gc.grants.iter().map(|g| g.ability);
        if let Some(id) = granted
            .into_iter()
            .find(|id| content.ability(*id).is_none())
        {
            return Err(MissingContent::Ability(id));
        }
        for activation in &gc.activations {
            let ability = content.granted(activation.ability);
            if !matches!(ability.tasks.get(activation.task), Some(Task::WaitDelay(_))) {
                return Err(MissingContent::Tasks(activation.ability));
            }
        }
        let running = gc.running.iter().map(|r| (r.effect, r.level, &r.stream));
        let waiting = gc.waiting.iter().map(|w| (w.effect, w.level, &w.stream));
        for (id, level, stream) in running.chain(waiting) {
            let effect = content.effect(id).ok_or(MissingContent::Effect(id))?;
            if !effect.has_magnitudes(&content, level, |id| gc.base.contains_key(&id))
                || (stream.is_none() && !effect.calculations.is_empty())
            {
                return Err(MissingContent::Values(id));
            }
        }
    }
    Ok(())
}

/// Gives an entity the attributes, abilities and tags of a configuration. It replaces the controller
/// that the entity has, with its effects. All random draws on the entity follow from the seed.
///
/// # Errors
/// If the content has no such configuration.
///
/// # Panics
/// If the entity is gone.
pub fn add_controller(
    world: &mut World,
    entity: Entity,
    config: ControllerId,
    seed: u64,
) -> Result<(), MissingContent> {
    let content = content(world);
    let found = content
        .controller(config)
        .ok_or(MissingContent::Controller(config))?;
    let controller = {
        let controllers = world.read::<Controller>();
        let mut clock = world.resource_mut::<Clock>();
        clock.last_rank += 1;
        Controller::new(
            config,
            found,
            seed,
            clock.last_rank,
            controllers.get(entity),
        )
    };
    world.insert(entity, controller);
    notes(world).add(entity, Noted::Reset);
    Ok(())
}

/// Puts an entity on a side, instead of the one of its configuration. Call it right after
/// [`add_controller`]: UGAS §17.2 has teams that never change. `false` if there is no controller.
pub fn set_team(world: &mut World, entity: Entity, team: Option<TeamId>) -> bool {
    let mut controllers = world.write::<Controller>();
    let Some(gc) = controllers.get_mut(entity) else {
        return false;
    };
    gc.team = team;
    true
}

/// Grants an ability to an entity, also if it has the ability already. `None` if the entity has no
/// controller, or if the content doesn't have the ability. The [`warnings`](Content::warnings) name
/// those that can't work.
pub fn grant(world: &mut World, target: Entity, ability: AbilityGrant) -> Option<GrantHandle> {
    content(world).ability(ability.ability)?;
    let mut controllers = world.write::<Controller>();
    Some(controllers.get_mut(target)?.grant(ability, None))
}

/// Takes a grant back, and cancels the ability if it runs. An attempt of it that awaits validation
/// ends with [`Cancelled`](crate::validation::Outcome::Cancelled). `false` if it's gone already, or
/// if an active effect holds it: remove the effect then.
pub fn ungrant(world: &mut World, target: Entity, handle: GrantHandle) -> bool {
    let mut runtime = Runtime::new(world);
    let Some(gc) = runtime.controllers.get(target) else {
        return false;
    };
    let mut grants = gc.grants.iter();
    if !grants.any(|grant| grant.handle == handle && grant.source.is_none()) {
        return false;
    }
    runtime.end_attempts(target, &[handle]);
    let gc = runtime.on(target);
    gc.grants.retain(|grant| grant.handle != handle);
    true
}

/// Applies an effect to an entity, now.
///
/// # Errors
/// If a test of UGAS §9.1 fails, or a Base Value would not be finite. Nothing has changed then, except
/// that an effect with calculations has drawn from the entity's random stream.
pub fn apply(world: &mut World, target: Entity, spec: EffectSpec) -> Result<Application, Rejected> {
    let source = Source {
        instigator: Some(target),
        ability: None,
    };
    Runtime::new(world).apply(target, spec, source, AppliedBy::Call, None)
}

/// As [`apply`], but nobody is the instigator. UGAS §17.4 wants this for a region.
///
/// # Errors
/// As [`apply`].
pub fn apply_from_world(
    world: &mut World,
    target: Entity,
    spec: EffectSpec,
) -> Result<Application, Rejected> {
    let source = Source {
        instigator: None,
        ability: None,
    };
    Runtime::new(world).apply(target, spec, source, AppliedBy::Call, None)
}

/// Removes an active or waiting effect. `false` if it's gone already.
///
/// # Errors
/// If the effect that waited for it starts, and its execution fails. Nothing has changed then.
pub fn remove(world: &mut World, target: Entity, handle: Handle) -> Result<bool, Overflow> {
    Runtime::new(world).attempt(target, |runtime| runtime.remove(target, handle))
}

/// Moves the clock to `to` and processes everything due before that. What is due at `to` itself
/// stays: calls made at an instant come first (UGAS §9.3 rule 4). Does nothing if `to` has passed.
///
/// An owner that awaits an update of [`prediction`](crate::prediction) doesn't run: it shows its
/// baseline, and what it has due moves with the clock (UGAS §13.8.2).
///
/// # Errors
/// If an execution fails. What came before it has happened. The failed one stays due.
pub fn advance(world: &mut World, to: Time) -> Result<(), Overflow> {
    let mut runtime = Runtime::holding(world);
    let start = runtime.clock.now;
    if to <= start {
        return Ok(());
    }
    let result = runtime.run(|at| at < to);
    if result.is_ok() {
        runtime.clock.now = to;
    }
    // Only by the time that passed: after a failure, a retry moves the clock on from where it stopped.
    let length = runtime.clock.now.since(start);
    let held = runtime.predictors.as_ref().map(|p| held(p));
    for owner in held.into_iter().flatten() {
        runtime.on(owner).shift(length);
    }
    result
}

/// Processes what is due at the current instant too. Afterwards, no more calls should be made at it.
///
/// # Errors
/// As [`advance`].
pub fn settle(world: &mut World) -> Result<(), Overflow> {
    let mut runtime = Runtime::holding(world);
    let now = runtime.clock.now;
    runtime.run(|at| at <= now)
}

/// The system that runs UGAS for one tick. Systems that apply effects come before it: their calls
/// are at the start of the tick.
///
/// If an execution fails, the schedule's tick ends with an error that names this system.
pub fn tick(world: &mut World) {
    {
        let start = world.resource::<Clock>().now;
        let mut events = world.resource_mut::<Events>();
        events.effects.retain(|e| e.at >= start);
        events.abilities.retain(|e| e.at >= start);
    }
    if let Err(overflow) = advance(world, Time::from_ticks(world.tick() + 1)) {
        // A system can't return an error. The schedule makes one from a value that isn't finite.
        let mut runtime = Runtime::new(world);
        let base = &mut runtime.on(overflow.target).base;
        base.insert(overflow.attribute, f64::NAN);
    }
}

/// A looping cue that an entity shows now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveCue {
    pub tag: TagId,
    pub effect: EffectId,
    pub level: NonZeroU32,
}

/// An effect that an entity has now. One that waits in a queue isn't active.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveEffect {
    pub handle: Handle,
    pub effect: EffectId,
    pub level: NonZeroU32,
    /// `None` for an infinite effect.
    pub end: Option<Time>,
    /// Who applied it, or the entity itself if a call did. It may be gone. `None` after a load of a
    /// save document that names nobody.
    pub instigator: Option<Entity>,
    /// The ability that applied it, if one did.
    pub ability: Option<AbilityId>,
    /// When it became active on this clock.
    pub start: Time,
    /// How much of its schedule had passed at `start`. Zero, unless a save document brought it.
    pub age: Time,
    /// The periodic executions it has done, without the one on application. The time since the last
    /// one is `now - start + age - executions × period`.
    pub executions: u64,
}

impl ActiveEffect {
    fn new(running: &Running) -> Self {
        Self {
            handle: running.handle,
            effect: running.effect,
            level: running.level,
            end: running.end,
            start: running.start,
            age: running.age,
            executions: running.executions,
            instigator: running.source.instigator,
            ability: running.source.ability,
        }
    }
}

/// How an active effect changes the Current Value of an attribute.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ActiveModifier<'a> {
    pub effect: ActiveEffect,
    pub operation: Operation,
    pub value: f64,
    pub channel: Option<&'a str>,
    /// Of the effect. See [`EffectDef::priority`](crate::content::EffectDef::priority).
    pub priority: i64,
}

/// Reads the controller of an entity.
pub struct View<'w> {
    content: Arc<Content>,
    controller: Ref<'w, Controller>,
}

/// `None` if the entity is gone or has no controller.
#[must_use]
pub fn view(world: &World, entity: Entity) -> Option<View<'_>> {
    let controller = Ref::filter_map(world.read::<Controller>(), |c| c.get(entity)).ok()?;
    Some(View {
        content: content(world),
        controller,
    })
}

impl View<'_> {
    /// Its side (UGAS §17.2). It never changes.
    #[must_use]
    pub fn team(&self) -> Option<TeamId> {
        self.controller.team
    }

    /// Orders all controllers by when they were made: the one made first is the lowest. UGAS §17.2
    /// calls it creation order. A number of its own, so a dead entity's index doesn't count.
    #[must_use]
    pub fn born(&self) -> u64 {
        self.controller.born
    }

    /// `None` if the controller lacks the attribute.
    #[must_use]
    pub fn base(&self, attribute: AttributeId) -> Option<f64> {
        self.controller.base.get(&attribute).copied()
    }

    /// The Base Value with all active effects, clamped. `None` if the controller lacks the attribute.
    /// Not always finite: active effects can take it beyond `f64`.
    #[must_use]
    pub fn current(&self, attribute: AttributeId) -> Option<f64> {
        self.controller.current(&self.content, attribute)
    }

    /// The names of its attributes, always in the same order.
    pub fn attributes(&self) -> impl Iterator<Item = &str> {
        let config = self.content.controller(self.controller.config);
        let attributes = config.into_iter().flat_map(|c| c.attributes.values());
        attributes.map(|attribute| &attribute.name[..])
    }

    /// The active effects, in the order they became active.
    pub fn effects(&self) -> impl Iterator<Item = ActiveEffect> {
        self.controller.running.iter().map(ActiveEffect::new)
    }

    /// The handles of all effects that it has: the active ones and those that wait in a queue.
    pub fn handles(&self) -> impl Iterator<Item = Handle> {
        let running = self.controller.running.iter().map(|r| r.handle);
        running.chain(self.controller.waiting.iter().map(|w| w.handle))
    }

    /// The effects that wait in a queue (`RunInSequence`), in the order they were applied: the
    /// handle of each, and its effect.
    pub fn waiting(&self) -> impl Iterator<Item = (Handle, EffectId)> {
        self.controller.waiting.iter().map(|w| (w.handle, w.effect))
    }

    /// What the active effects do to an attribute, in the order they became active.
    pub fn modifiers(&self, attribute: AttributeId) -> impl Iterator<Item = ActiveModifier<'_>> {
        let held = self.controller.held(&self.content, attribute);
        held.map(|held| ActiveModifier {
            effect: ActiveEffect::new(held.running),
            operation: held.modifier.operation,
            value: held.value,
            channel: held.modifier.channel.as_deref(),
            priority: held.priority,
        })
    }

    /// The bound that holds the Current Value now, if one does.
    #[must_use]
    pub fn clamp(&self, attribute: AttributeId) -> Option<Clamp> {
        let before = self.controller.unclamped(&self.content, attribute)?;
        let after = self.current(attribute)?;
        self.controller
            .clamp(&self.content, attribute, before, after)
    }

    /// How often this very tag is given (`ExplicitTagCounts`).
    #[must_use]
    pub fn tag_count(&self, tag: TagId) -> usize {
        self.controller.tag_count(&self.content, tag, false)
    }

    /// How often this tag or one below it is given (`AllTagCounts`).
    #[must_use]
    pub fn all_tag_count(&self, tag: TagId) -> usize {
        self.controller.tag_count(&self.content, tag, true)
    }

    /// The abilities of the entity, in the order they were granted.
    #[must_use]
    pub fn grants(&self) -> &[Grant] {
        &self.controller.grants
    }

    /// Whether the ability of this grant runs.
    #[must_use]
    pub fn is_active(&self, grant: GrantHandle) -> bool {
        self.controller.activations.iter().any(|a| a.grant == grant)
    }

    /// The grants whose abilities run, in the order of their activations.
    pub fn active(&self) -> impl Iterator<Item = GrantHandle> {
        self.controller.activations.iter().map(|a| a.grant)
    }

    /// Whether the entity can pay this cost of an ability, an instant effect. `false` also if it lacks
    /// an attribute of the cost, or a magnitude has no value. If the cost is random, this looks at
    /// what an activation would pay now. An [`apply`] draws other numbers.
    #[must_use]
    pub fn affordable(&self, cost: EffectSpec) -> bool {
        self.content.effect(cost.effect).is_some_and(|effect| {
            effect.duration == Duration::Instant
                && self
                    .controller
                    .affordable(&self.content, effect, cost.level, false)
        })
    }

    /// One entry per cue, with the first active effect that shows it.
    #[must_use]
    pub fn active_cues(&self) -> Vec<ActiveCue> {
        let mut cues: Vec<ActiveCue> = vec![];
        for running in &self.controller.running {
            for cue in &self.content.known(running.effect).cues {
                if cues.iter().all(|c| c.tag != cue.id()) {
                    cues.push(ActiveCue {
                        tag: cue.id(),
                        effect: running.effect,
                        level: running.level,
                    });
                }
            }
        }
        cues
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ability::activate_by_name;
    use crate::content::{
        AbilityDef, AttributeDef, AttributeSet, ControllerDef, Definitions, EffectDef, Magnitude,
        Period,
    };

    const WALKER: &str = "Walker";

    /// A walker who waits 1 s when it casts, with a burn of 3 s that ticks every second, and a buff of
    /// 3 s.
    fn world() -> (World, Entity) {
        let lasting = |name: &str| EffectDef {
            name: name.into(),
            duration: Duration::HasDuration(Magnitude::Value(3.0)),
            ..EffectDef::default()
        };
        let burn = EffectDef {
            period: Some(Period {
                seconds: 1.0,
                execute_on_application: false,
            }),
            ..lasting("Burn")
        };
        let content = Content::new(Definitions {
            effects: vec![burn, lasting("Buff")],
            controllers: vec![ControllerDef {
                name: WALKER.into(),
                attribute_sets: vec![AttributeSet {
                    name: "Stats".into(),
                    attributes: vec![AttributeDef {
                        name: "Health".into(),
                        base: 10.0,
                        min: None,
                        max: None,
                    }],
                }],
                abilities: vec![AbilityGrant::new(AbilityId::of("Cast"))],
                ..ControllerDef::default()
            }],
            abilities: vec![AbilityDef {
                name: "Cast".into(),
                tasks: vec![Task::WaitDelay(1.0)],
                ..AbilityDef::default()
            }],
            ..Definitions::default()
        });
        let mut world = World::new();
        install(&mut world, Arc::new(content.unwrap()));
        let walker = world.spawn();
        add_controller(&mut world, walker, ControllerId::of(WALKER), 1).unwrap();
        (world, walker)
    }

    fn seconds(seconds: f64) -> Time {
        Time::from_seconds(seconds).unwrap()
    }

    /// Moves the clock without processing what is due, as bytes from outside can.
    fn skip_to(world: &World, to: f64) -> Result<(), Unfit> {
        world.resource_mut::<Clock>().now = Time::from_seconds(to).unwrap();
        check(world, None)
    }

    #[test]
    fn a_wait_before_the_clock_is_refused() {
        let (mut world, walker) = world();
        activate_by_name(&mut world, walker, AbilityId::of("Cast"), None).unwrap();
        assert_eq!(skip_to(&world, 1.0), Ok(()));
        let overdue = Unfit::Overdue {
            entity: walker,
            at: seconds(1.0),
        };
        assert_eq!(skip_to(&world, 1.5), Err(overdue));
    }

    #[test]
    fn an_execution_before_the_clock_is_refused() {
        let (mut world, walker) = world();
        apply(&mut world, walker, EffectSpec::new(EffectId::of("Burn"))).unwrap();
        assert_eq!(skip_to(&world, 1.0), Ok(()));
        let overdue = Unfit::Overdue {
            entity: walker,
            at: seconds(1.0),
        };
        assert_eq!(skip_to(&world, 2.5), Err(overdue));
    }

    /// The second input of #412: the times of an instance put billions of executions before the
    /// clock, which stays at the tick.
    #[test]
    fn an_age_that_puts_executions_before_the_clock_is_refused() {
        let (mut world, walker) = world();
        apply(&mut world, walker, EffectSpec::new(EffectId::of("Burn"))).unwrap();
        let age = |age: f64| {
            let mut controllers = world.write::<Controller>();
            let running = &mut controllers.get_mut(walker).unwrap().running[0];
            running.age = seconds(age);
            running.end = None;
        };
        age(1e9);
        let overdue = Unfit::Overdue {
            entity: walker,
            at: Time::ZERO,
        };
        assert_eq!(skip_to(&world, 0.5), Err(overdue));
        // Also if they fall at the clock itself: the start.
        assert_eq!(skip_to(&world, 0.0), Err(overdue));
        // One may: a `periodElapsed` just below the period rounds up to it.
        age(1.0);
        assert_eq!(skip_to(&world, 0.0), Ok(()));
    }

    /// UGAS §14.3.3: where the clock has stopped, it tells no executions apart.
    #[test]
    fn a_periodic_effect_at_the_end_of_the_clock_is_refused() {
        let (mut world, walker) = world();
        apply(&mut world, walker, EffectSpec::new(EffectId::of("Burn"))).unwrap();
        world.write::<Controller>().get_mut(walker).unwrap().running[0].end = None;
        let window = Unfit::Window {
            entity: walker,
            effect: EffectId::of("Burn"),
        };
        world.resource_mut::<Clock>().now = Time::MAX;
        assert_eq!(check(&world, None), Err(window));
        // A waiting one would start there.
        let mut controllers = world.write::<Controller>();
        let gc = controllers.get_mut(walker).unwrap();
        let running = gc.running.pop().unwrap();
        gc.waiting.push(Waiting {
            handle: running.handle,
            effect: running.effect,
            level: running.level,
            duration: None,
            stream: None,
            source: running.source,
        });
        drop(controllers);
        assert_eq!(check(&world, None), Err(window));
    }

    /// #604: `end` skips an instance that is ending already, so its expiry stayed due at the same
    /// instant, and a tick never ended.
    #[test]
    fn an_effect_or_ability_that_is_ending_is_refused() {
        let (mut world, walker) = world();
        apply(&mut world, walker, EffectSpec::new(EffectId::of("Buff"))).unwrap();
        activate_by_name(&mut world, walker, AbilityId::of("Cast"), None).unwrap();
        assert_eq!(check(&world, None), Ok(()));
        let ending = Err(Unfit::Ending { entity: walker });
        let set = |effect: bool, ability: bool| {
            let mut controllers = world.write::<Controller>();
            let gc = controllers.get_mut(walker).unwrap();
            gc.running[0].ending = effect;
            gc.activations[0].ending = ability;
        };
        set(true, false);
        assert_eq!(check(&world, None), ending);
        set(false, true);
        assert_eq!(check(&world, None), ending);
        set(false, false);
        assert_eq!(check(&world, None), Ok(()));
    }

    #[test]
    fn an_end_before_the_clock_is_refused() {
        let (mut world, walker) = world();
        apply(&mut world, walker, EffectSpec::new(EffectId::of("Buff"))).unwrap();
        assert_eq!(skip_to(&world, 3.0), Ok(()));
        let overdue = Unfit::Overdue {
            entity: walker,
            at: seconds(3.0),
        };
        assert_eq!(skip_to(&world, 3.5), Err(overdue));
    }
}
