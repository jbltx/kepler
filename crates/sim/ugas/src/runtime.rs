use crate::content::{Content, Duration, ExecutionPolicy, OverflowPolicy};
use crate::controller::{Controller, Handle, Running, Waiting};
use crate::{AttributeId, ControllerId, EffectId, TagId, Time};
use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Column, Entity, Part, Resource, World};
use serde::{Deserialize, Serialize};
use std::cell::{Ref, RefMut};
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
struct Clock {
    now: Time,
    last_rank: u64,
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

/// Why an application failed. It changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

/// State refers to a definition that the content doesn't have.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MissingContent {
    Controller(ControllerId),
    Effect(EffectId),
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

fn content(world: &World) -> Arc<Content> {
    world.part::<Loaded>(CONTENT).0.clone()
}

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

    /// Call it in an [`attempt`](Self::attempt), as all below that can fail.
    fn apply(&mut self, target: Entity, spec: EffectSpec) -> Result<Application, Rejected> {
        let content = self.content.clone();
        let effect = content.effect(spec.effect).ok_or(Rejected::UnknownEffect)?;
        let now = self.clock.now;
        let gc = self
            .controllers
            .get_mut(target)
            .ok_or(Rejected::NoController)?;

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
                    .value()
                    .and_then(Time::duration)
                    .ok_or(Rejected::Magnitude)?,
            ),
            Duration::Instant | Duration::Infinite => None,
        };
        // A modifier of an attribute that the target lacks is skipped, so it can't fail either.
        if effect
            .modifiers
            .iter()
            .any(|m| gc.base.contains_key(&m.attribute) && m.magnitude.value().is_none())
        {
            return Err(Rejected::Magnitude);
        }

        if effect.duration == Duration::Instant {
            let handle = gc.next_handle();
            self.write(target, spec.effect)?;
            self.emit(target, spec, handle, EventKind::Applied);
            self.execute_cues(target, spec, handle);
            return Ok(Application {
                outcome: Outcome::Applied,
                handle,
            });
        }

        let longer = |running: &Running| match (running.end, duration) {
            (Some(end), Some(duration)) => {
                Some(end.max(effect.end(running.start, now.after(duration))))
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
        self.on(target).running.push(Running {
            handle: instance.handle,
            effect: instance.effect,
            level: instance.level,
            rank,
            start: now,
            end: instance
                .duration
                .map(|length| effect.end(now, now.after(length))),
            executions: 0,
        });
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
        self.write(target, spec.effect)?;
        self.emit(target, spec, handle, EventKind::Executed);
        self.execute_cues(target, spec, handle);
        Ok(())
    }

    fn write(&mut self, target: Entity, effect: EffectId) -> Result<(), Overflow> {
        let content = self.content.clone();
        self.on(target)
            .execute(&content, content.known(effect))
            .map_err(|attribute| Overflow {
                target,
                effect,
                attribute,
            })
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
        self.end(target, handle, EventKind::Removed)
    }

    /// Ends an active instance and starts the one that waits for it.
    fn end(&mut self, target: Entity, handle: Handle, kind: EventKind) -> Result<bool, Overflow> {
        let content = self.content.clone();
        let gc = self.on(target);
        let Some(position) = gc.running.iter().position(|r| r.handle == handle) else {
            return Ok(false);
        };
        let ended = gc.running.remove(position);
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
        Ok(true)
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

    /// Processes what is due while `is_due` says so, on all controllers together: by time, then
    /// executions before expiries, then by when the instances became active (UGAS §9.3 rule 4).
    /// If one fails, those before it have happened.
    fn run(&mut self, is_due: impl Fn(Time) -> bool) -> Result<(), Overflow> {
        let content = self.content.clone();
        loop {
            let next = self
                .controllers
                .iter()
                .flat_map(|(entity, gc)| gc.running.iter().map(move |r| (entity, r)))
                .filter_map(|(entity, running)| {
                    let execution = running.next_execution(content.known(running.effect));
                    let (at, due) = match execution {
                        Some(at) => (at, Due::Execution),
                        None => (running.end?, Due::Expiry),
                    };
                    (at < Time::MAX && is_due(at)).then_some((
                        at,
                        due,
                        running.rank,
                        entity,
                        running.handle,
                    ))
                })
                .min_by_key(|(at, due, rank, ..)| (*at, *due, *rank));
            let Some((at, due, _, target, handle)) = next else {
                return Ok(());
            };
            self.attempt(target, |runtime| runtime.happen(at, due, target, handle))?;
        }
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
                let running = self
                    .on(target)
                    .running
                    .iter_mut()
                    .find(|r| r.handle == handle)
                    .expect("found by the caller");
                running.executions += 1;
                let spec = EffectSpec {
                    effect: running.effect,
                    level: running.level,
                };
                self.execute(target, spec, handle)
            }
            Due::Expiry => self.end(target, handle, EventKind::Expired).map(|_| ()),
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
        let running = gc.running.iter().map(|r| r.effect);
        for effect in running.chain(gc.waiting.iter().map(|w| w.effect)) {
            if content.effect(effect).is_none() {
                return Err(MissingContent::Effect(effect));
            }
        }
    }
    Ok(())
}

/// Gives an entity the attributes and tags of a configuration. It replaces the controller that the
/// entity has, with its effects.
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
) -> Result<(), MissingContent> {
    let content = content(world);
    let found = content
        .controller(config)
        .ok_or(MissingContent::Controller(config))?;
    let last_handle = world
        .read::<Controller>()
        .get(entity)
        .map_or(0, |replaced| replaced.last_handle);
    world.insert(entity, Controller::new(config, found, last_handle));
    Ok(())
}

/// Applies an effect to an entity, now.
///
/// # Errors
/// If a test of UGAS §9.1 fails, or a Base Value would not be finite. Nothing has changed then.
pub fn apply(world: &mut World, target: Entity, spec: EffectSpec) -> Result<Application, Rejected> {
    Runtime::new(world).attempt(target, |runtime| runtime.apply(target, spec))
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
