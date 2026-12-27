use crate::content::{AbilityGrant, Content, Duration, ExecutionPolicy, OverflowPolicy};
use crate::controller::{Controller, Grant, GrantHandle, Handle, Running, Waiting};
use crate::{AbilityId, AttributeId, ControllerId, EffectId, InputId, TagId, Time};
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

/// Content isn't state: a snapshot and a hash hold nothing of it.
struct Loaded(Arc<Content>);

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
    /// An effect that another one applies when it expires. It changed nothing, and its handle names
    /// nothing. A call to [`apply`] gets its error back instead.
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
pub struct Events(Vec<Event>);

impl Events {
    #[must_use]
    pub fn as_slice(&self) -> &[Event] {
        &self.0
    }

    /// Takes the events out, for a caller that moves the clock itself.
    pub fn take(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.0)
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
    /// The name of an ability.
    Ability(AbilityId),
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
struct Runtime<'w> {
    content: Arc<Content>,
    clock: RefMut<'w, Clock>,
    events: RefMut<'w, Events>,
    controllers: RefMut<'w, Column<Controller>>,
}

pub(crate) fn content(world: &World) -> Arc<Content> {
    world.part::<Loaded>(CONTENT).0.clone()
}

/// The events to come, in the order of UGAS §9.3 rule 4: by time, then executions before expiries,
/// then by when the instances became active. The rank is different for each instance.
type Queue = BTreeMap<(Time, Due, u64), (Entity, Handle)>;

/// What an instance does next on its own. At one instant, executions come first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    Execution,
    Expiry,
}

impl<'w> Runtime<'w> {
    fn new(world: &'w World) -> Self {
        Self {
            content: content(world),
            clock: world.resource_mut(),
            events: world.resource_mut(),
            controllers: world.write(),
        }
    }

    /// The controller of an entity that is known to have one.
    fn on(&mut self, target: Entity) -> &mut Controller {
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

    /// Does something to one entity. If it fails, it has changed nothing.
    fn attempt<T, E>(
        &mut self,
        target: Entity,
        act: impl FnOnce(&mut Self) -> Result<T, E>,
    ) -> Result<T, E> {
        let controller = self.controllers.get(target).cloned();
        let (now, last_rank) = (self.clock.now, self.clock.last_rank);
        let events = self.events.0.len();
        let result = act(self);
        if let (Err(_), Some(controller)) = (&result, controller) {
            *self.on(target) = controller;
            self.clock.now = now;
            self.clock.last_rank = last_rank;
            self.events.0.truncate(events);
        }
        result
    }

    fn apply(&mut self, target: Entity, spec: EffectSpec) -> Result<Application, Rejected> {
        let content = self.content.clone();
        let effect = content.effect(spec.effect).ok_or(Rejected::UnknownEffect)?;
        let gc = self
            .controllers
            .get_mut(target)
            .ok_or(Rejected::NoController)?;
        // Before the tests, so an application that fails has drawn it too.
        let stream = (!effect.calculations.is_empty()).then(|| gc.stream.derive());
        self.attempt(target, |runtime| {
            let application = runtime.make(target, spec, stream)?;
            runtime.remove_matching(target, spec.effect)?;
            Ok(application)
        })
    }

    /// The application itself. Call it in an [`attempt`](Self::attempt), as all below that can fail.
    fn make(
        &mut self,
        target: Entity,
        spec: EffectSpec,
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

        if effect.duration == Duration::Instant {
            let handle = gc.next_handle();
            self.write(target, spec, stream.as_mut())?;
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
            }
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
        let instance = Waiting {
            handle,
            effect: spec.effect,
            level: spec.level,
            duration,
            stream,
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
        });
        for ability in &effect.granted_abilities {
            gc.grant(*ability, Some(instance.handle));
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
        self.write(target, spec, stream.as_mut())?;
        self.running(target, handle).stream = stream;
        self.emit(target, spec, handle, EventKind::Executed);
        self.execute_cues(target, spec, handle);
        Ok(())
    }

    fn write(
        &mut self,
        target: Entity,
        spec: EffectSpec,
        stream: Option<&mut Pcg32>,
    ) -> Result<(), Overflow> {
        let content = self.content.clone();
        let effect = content.known(spec.effect);
        let gc = self.on(target);
        let mut changes = gc.changes(&content, effect, spec.level);
        if let Some(stream) = stream {
            for calculation in &effect.calculations {
                changes.extend(calculation.execute(stream));
            }
        }
        gc.write(&content, changes).map_err(|attribute| Overflow {
            target,
            effect: spec.effect,
            attribute,
        })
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
    fn remove(&mut self, target: Entity, handle: Handle) -> Result<bool, Overflow> {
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

    /// Ends an active instance and starts the one that waits for it. `None` if there is no such
    /// instance.
    fn end(
        &mut self,
        target: Entity,
        handle: Handle,
        kind: EventKind,
    ) -> Result<Option<EffectSpec>, Overflow> {
        let content = self.content.clone();
        let gc = self.on(target);
        let Some(position) = gc.running.iter().position(|r| r.handle == handle) else {
            return Ok(None);
        };
        let ended = gc.running.remove(position);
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
        Ok(Some(spec))
    }

    fn emit(&mut self, target: Entity, spec: EffectSpec, handle: Handle, kind: EventKind) {
        self.events.0.push(Event {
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

    /// Adds the next event of each instance of an entity, if it is due.
    fn enqueue(&self, target: Entity, is_due: impl Fn(Time) -> bool, queue: &mut Queue) {
        let Some(gc) = self.controllers.get(target) else {
            return;
        };
        for running in &gc.running {
            if let Some((at, due)) = self.next(running)
                && at < Time::MAX
                && is_due(at)
            {
                queue.insert((at, due, running.rank), (target, running.handle));
            }
        }
    }

    fn next(&self, running: &Running) -> Option<(Time, Due)> {
        match running.next_execution(self.content.known(running.effect)) {
            Some(at) => Some((at, Due::Execution)),
            None => Some((running.end?, Due::Expiry)),
        }
    }

    /// Processes what is due while `is_due` says so, on all controllers together. If one fails, those
    /// before it have happened.
    fn run(&mut self, is_due: impl Fn(Time) -> bool) -> Result<(), Overflow> {
        let mut queue = Queue::new();
        for (entity, _) in self.controllers.iter() {
            self.enqueue(entity, &is_due, &mut queue);
        }
        while let Some(((at, due, _), (target, handle))) = queue.pop_first() {
            // What happened since may have ended the instance, or moved its end.
            let gc = self.on(target);
            let instance = gc.running.iter().find(|r| r.handle == handle).cloned();
            if instance.is_none_or(|r| self.next(&r) != Some((at, due))) {
                continue;
            }
            self.attempt(target, |runtime| runtime.happen(at, due, target, handle))?;
            // An event changes nothing but its own entity.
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
                if let Some(expired) = self.end(target, handle, EventKind::Expired)? {
                    self.follow_up(target, expired);
                }
                Ok(())
            }
        }
    }

    /// Applies the expiration effects of an instance that expired. One that fails stops no other
    /// (UGAS §9.2).
    fn follow_up(&mut self, target: Entity, expired: EffectSpec) {
        let content = self.content.clone();
        for effect in &content.known(expired.effect).expiration_effects {
            let spec = EffectSpec {
                effect: *effect,
                level: expired.level,
            };
            if let Err(why) = self.apply(target, spec) {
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
    world.add_part(CONTENT, Loaded(content));
    world.register::<Controller>();
    world.set_resource(Clock::default());
    world.set_resource(Events::default());
}

/// Whether the content has everything that the state refers to. Call it after loading a snapshot
/// that another version of the content may have made: the other functions panic if an effect is gone.
///
/// # Errors
/// Names the first definition that is missing.
pub fn check(world: &World) -> Result<(), MissingContent> {
    let content = content(world);
    for (_, gc) in world.read::<Controller>().iter() {
        if content.controller(gc.config).is_none() {
            return Err(MissingContent::Controller(gc.config));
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
        Controller::new(config, found, seed, controllers.get(entity))
    };
    world.insert(entity, controller);
    Ok(())
}

/// Grants an ability to an entity, also if it has the ability already. `None` if the entity has no
/// controller.
pub fn grant(world: &mut World, target: Entity, ability: AbilityGrant) -> Option<GrantHandle> {
    let mut controllers = world.write::<Controller>();
    Some(controllers.get_mut(target)?.grant(ability, None))
}

/// Takes a grant back. `false` if it's gone already, or if an active effect holds it: remove the
/// effect then.
pub fn ungrant(world: &mut World, target: Entity, handle: GrantHandle) -> bool {
    let mut controllers = world.write::<Controller>();
    let Some(gc) = controllers.get_mut(target) else {
        return false;
    };
    let before = gc.grants.len();
    gc.grants
        .retain(|grant| grant.handle != handle || grant.source.is_some());
    gc.grants.len() < before
}

/// Applies an effect to an entity, now.
///
/// # Errors
/// If a test of UGAS §9.1 fails, or a Base Value would not be finite. Nothing has changed then, except
/// that an effect with calculations has drawn from the entity's random stream.
pub fn apply(world: &mut World, target: Entity, spec: EffectSpec) -> Result<Application, Rejected> {
    Runtime::new(world).apply(target, spec)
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
/// # Errors
/// If an execution fails. What came before it has happened. The failed one stays due.
pub fn advance(world: &mut World, to: Time) -> Result<(), Overflow> {
    let mut runtime = Runtime::new(world);
    if to > runtime.clock.now {
        runtime.run(|at| at < to)?;
        runtime.clock.now = to;
    }
    Ok(())
}

/// Processes what is due at the current instant too. Afterwards, no more calls should be made at it.
///
/// # Errors
/// As [`advance`].
pub fn settle(world: &mut World) -> Result<(), Overflow> {
    let mut runtime = Runtime::new(world);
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
        world.resource_mut::<Events>().0.retain(|e| e.at >= start);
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

    /// Whether the entity can pay this cost, an instant effect. `false` also if it lacks an attribute
    /// of the cost, or a magnitude has no value.
    #[must_use]
    pub fn affordable(&self, cost: EffectSpec) -> bool {
        self.content.effect(cost.effect).is_some_and(|effect| {
            effect.duration == Duration::Instant
                && self
                    .controller
                    .affordable(&self.content, effect, cost.level)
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
