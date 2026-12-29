//! Save documents: the portable form of one controller (UGAS §14).
//!
//! They are not the world's own [`save`](World::save), which is smaller, holds the whole world and
//! needs the same version of the game. A document can be read by people, edited, and loaded into
//! another world, at another time.
//!
//! This module only turns state into plain data and back. Reading and writing JSON or files is up to
//! the caller.

mod advance;
mod document;

pub use advance::{Advanced, MissedExecutions, MissedExpiration, advance};
pub use document::{
    Captured, Digits, DurationPolicy, Kind, PeriodicState, QueuePlace, Record, SavedAttribute,
    SavedGrant, SavedRegion, SavedSet, SavedStream, Snapshot, VERSION,
};

use crate::content::{Config, Content, Duration, EffectDef, ExecutionPolicy};
use crate::controller::{Controller, Grant, GrantHandle, Handle, Running, Source, Waiting};
use crate::runtime::{Clock, MissingContent, Overflow, Runtime, content, notes, settle};
use crate::time::{Schedule, Time};
use crate::trace::Noted;
use crate::{AbilityId, AttributeId, EffectId, InputId};
use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_math::f64::{min, round};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;

/// How far a Current Value may be from the copy in a document, absolute or relative.
const TOLERANCE: f64 = 1e-9;

/// Why a document isn't accepted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    UnsupportedVersion,
    /// It breaks a rule that needs no content, such as a handle that is there twice.
    Malformed,
    /// It names something that the content or the entity doesn't have. Also if it belongs to another
    /// owner, or if the entity has no controller.
    UnknownReference,
    /// A record doesn't fit its effect, or an attribute has no value.
    ContentMismatch,
    /// A Current Value isn't what the document says.
    ValueMismatch,
    /// UGAS allows it, but this crate can't do it yet.
    NotSupported,
    /// The time to advance by is negative or not finite.
    InvalidTime,
    /// The times of a record don't fit the clock (UGAS §14.3.3): the clock can't tell the executions
    /// of its period apart where it began, now, or where an advance would run it to.
    ClockMismatch,
}

/// A document that wasn't accepted. Nothing has changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Refused {
    pub reason: Reason,
    /// For people.
    pub detail: String,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.reason, self.detail)
    }
}

impl std::error::Error for Refused {}

fn refuse<T>(reason: Reason, detail: impl Into<String>) -> Result<T, Refused> {
    Err(Refused {
        reason,
        detail: detail.into(),
    })
}

/// Why there is no document.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// The entity is gone or has no controller.
    NoController,
    /// The content can't name something that the entity has.
    Missing(MissingContent),
    /// An execution that was due failed.
    Overflow(Overflow),
    /// No entity could load the document. Such as when a handle is above 2^62, or when the clock can't
    /// reach the next execution of an effect.
    Refused(Refused),
}

impl fmt::Display for CaptureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoController => f.write_str("the entity has no controller"),
            Self::Missing(missing) => missing.fmt(f),
            Self::Overflow(overflow) => overflow.fmt(f),
            Self::Refused(refused) => refused.fmt(f),
        }
    }
}

impl std::error::Error for CaptureError {}

/// `periodElapsed` and `remainingDuration` at `now`, for an instance with so many executions.
fn timers(
    schedule: Option<Schedule>,
    executions: u64,
    end: Option<Time>,
    now: Time,
) -> (Option<f64>, Option<f64>) {
    // Always below the period, also when `f64` seconds are coarser than a unit.
    let elapsed = schedule.map(|s| {
        let elapsed = s.elapsed_since(executions, now).seconds();
        min(elapsed, s.period.next_down())
    });
    let remaining = end.map(|end| {
        let left = end.since(now).seconds();
        let Some((schedule, elapsed)) = schedule.zip(elapsed) else {
            return left;
        };
        // UGAS §14.3.3: if it ends at one of its executions, the two numbers must say so exactly.
        let next = schedule.period - elapsed;
        let further = round((left - next) / schedule.period);
        let last = executions.saturating_add(1).saturating_add(further as u64);
        if further >= 0.0 && schedule.execution(last) == end {
            next + further * schedule.period
        } else {
            left
        }
    });
    (elapsed, remaining)
}

/// Where an instance of a document stands on a clock that shows `now`.
struct Resumed {
    start: Time,
    age: Time,
    end: Option<Time>,
}

impl Resumed {
    fn new(effect: &EffectDef, record: &Record, now: Time) -> Self {
        let age = effect.period.zip(record.periodic_state).map(|(p, state)| {
            let elapsed = Time::from_seconds(state.period_elapsed).unwrap_or_default();
            Time::periods(p.seconds, state.execution_count).after(elapsed)
        });
        let age = age.unwrap_or_default();
        let length = record.remaining_duration.and_then(Time::duration);
        let end = length.map(|length| effect.end(now, age, now.after(length)));
        Self {
            start: now,
            age,
            end,
        }
    }
}

/// How a document writes the last handle: 0 is none.
fn last_handle(number: u64) -> Option<Digits> {
    (number > 0).then_some(Digits(number))
}

fn save_stream(stream: &Pcg32) -> SavedStream {
    SavedStream {
        profile: Pcg32::PROFILE.into(),
        state: Digits(stream.state()),
        increment: Digits(stream.increment()),
        draws: stream.draws(),
    }
}

/// `None` only if the document wasn't checked.
fn load_stream(stream: &SavedStream) -> Option<Pcg32> {
    Pcg32::from_parts(stream.state.0, stream.increment.0, stream.draws)
}

/// Writes the state of an entity as a document. `owner` is a name for the entity that stays the same
/// from one session to the next.
///
/// First it processes what is due at this instant, as [`settle`] does, for the whole world. So make
/// no more calls at this instant.
///
/// A document has no running abilities. It holds what is left if they are all cancelled now (UGAS
/// §14.2). In the world they go on.
///
/// # Errors
/// If the entity has no controller, the content lacks a name, an execution at this instant fails, or
/// [`restore`] would refuse the document. Also if another entity applied an effect that is still
/// there: this crate has no name for that entity. What is due may have happened then.
pub fn capture(world: &mut World, entity: Entity, owner: &str) -> Result<Snapshot, CaptureError> {
    capture_without(world, entity, owner, &[])
}

/// As [`capture`], but the document has none of these effects, nor the abilities that they grant. In
/// the world they go on.
///
/// This is for the effects of a region. A document can't say yet that the entity is in one, so it
/// describes the entity outside of it.
///
/// # Errors
/// As [`capture`]. Also if another effect waits for one of these: it would wait for nothing.
pub fn capture_without(
    world: &mut World,
    entity: Entity,
    owner: &str,
    left_out: &[Handle],
) -> Result<Snapshot, CaptureError> {
    settle(world).map_err(CaptureError::Overflow)?;
    let mut runtime = Runtime::new(world);
    if !runtime.controllers.contains(entity) {
        return Err(CaptureError::NoController);
    }
    let gc = &mut runtime.without_activations(entity);
    gc.running.retain(|r| !left_out.contains(&r.handle));
    gc.waiting.retain(|w| !left_out.contains(&w.handle));
    gc.grants
        .retain(|g| g.source.is_none_or(|held| !left_out.contains(&held)));
    let is_running = |effect| gc.running.iter().any(|r| r.effect == effect);
    if let Some(waiting) = gc.waiting.iter().find(|w| !is_running(w.effect)) {
        let name = &runtime.content.known(waiting.effect).name;
        return Err(CaptureError::Refused(Refused {
            reason: Reason::NotSupported,
            detail: format!("`{name}` waits for an effect that is left out"),
        }));
    }
    let running = gc.running.iter_mut().map(|r| (r.effect, &mut r.source));
    let waiting = gc.waiting.iter_mut().map(|w| (w.effect, &mut w.source));
    for (effect, source) in running.chain(waiting) {
        let others = source.instigator.filter(|other| *other != entity);
        let Some(other) = others else { continue };
        if runtime.controllers.contains(other) {
            return Err(CaptureError::Refused(Refused {
                reason: Reason::NotSupported,
                detail: format!(
                    "another entity applied `{}`",
                    runtime.content.known(effect).name
                ),
            }));
        }
        source.instigator = None;
    }
    let (content, now) = (&runtime.content, runtime.clock.now);
    let config = content.controller(gc.config);
    let config = config.ok_or(CaptureError::Missing(MissingContent::Controller(gc.config)))?;
    let document = write(content, config, gc, now, owner).map_err(CaptureError::Missing)?;
    check(content, &document, &[config], now).map_err(CaptureError::Refused)?;
    Ok(document)
}

fn write(
    content: &Content,
    config: &Config,
    gc: &Controller,
    now: Time,
    owner: &str,
) -> Result<Snapshot, MissingContent> {
    if !gc.base.keys().eq(config.attributes.keys()) {
        return Err(MissingContent::Attributes(gc.config));
    }
    let sets = config.sets.iter().map(|(name, attributes)| SavedSet {
        name: name.clone(),
        attributes: attributes
            .iter()
            .map(|id| SavedAttribute {
                name: config.attributes[id].name.clone(),
                // JSON readers may lose the sign of a zero, so there is none.
                base_value: gc.base[id] + 0.0,
                current_value: gc
                    .current(content, *id)
                    .filter(|value| value.is_finite())
                    .map(|value| value + 0.0),
            })
            .collect(),
    });
    let mut granted_abilities = vec![];
    for grant in gc.grants.iter().filter(|grant| grant.source.is_none()) {
        let name = content.ability(grant.ability);
        let input = grant
            .input
            .map(|id| content.input(id).ok_or(MissingContent::Input(id)));
        granted_abilities.push(SavedGrant {
            ability_class: name
                .ok_or(MissingContent::Ability(grant.ability))?
                .name
                .clone(),
            level: grant.level,
            input_id: input.transpose()?.map(Into::into),
            handle: Digits(grant.handle.0),
        });
    }
    Ok(Snapshot {
        schema: None,
        kind: None,
        version: VERSION,
        owner_actor_id: owner.into(),
        capture_timestamp: None,
        attribute_sets: sets.collect(),
        active_effects: write_records(content, gc, now, owner)?,
        last_effect_handle: last_handle(gc.last_handle),
        last_grant_handle: last_handle(gc.last_grant),
        granted_abilities,
        regions: vec![],
        stream: Some(save_stream(&gc.stream)),
    })
}

/// Each effect has no instigator, or it is the entity itself.
fn write_records(
    content: &Content,
    gc: &Controller,
    now: Time,
    owner: &str,
) -> Result<Vec<Record>, MissingContent> {
    let record = |handle: Handle, id: EffectId, level, stream: &Option<Pcg32>, source: Source| {
        let effect = content.known(id);
        let ability = source.ability.map(|id| {
            let ability = content.ability(id).ok_or(MissingContent::Ability(id))?;
            Ok(ability.name.clone())
        });
        Ok(Record {
            handle: Digits(handle.0),
            effect_class: effect.name.clone(),
            duration_policy: match effect.duration {
                Duration::Infinite => DurationPolicy::Infinite,
                _ => DurationPolicy::HasDuration,
            },
            level,
            instigator: source.instigator.map(|_| owner.into()),
            source_ability: ability.transpose()?,
            remaining_duration: None,
            periodic_state: None,
            execution_policy_state: None,
            activation_order: None,
            captured_attributes: None,
            source_last_values: BTreeMap::new(),
            set_by_caller_magnitudes: BTreeMap::new(),
            custom_magnitudes: BTreeMap::new(),
            grant_handles: vec![],
            stream: stream.as_ref().map(save_stream),
        })
    };
    let mut records = vec![];
    for r in &gc.running {
        let effect = content.known(r.effect);
        let (elapsed, remaining) = timers(r.schedule(effect), r.executions, r.end, now);
        let held = gc.grants.iter().filter(|g| g.source == Some(r.handle));
        records.push(Record {
            remaining_duration: remaining,
            periodic_state: elapsed.map(|period_elapsed| PeriodicState {
                period_elapsed,
                execution_count: r.executions,
            }),
            grant_handles: held.map(|g| Digits(g.handle.0)).collect(),
            ..record(r.handle, r.effect, r.level, &r.stream, r.source)?
        });
    }
    let mut waiting = vec![];
    for w in &gc.waiting {
        waiting.push(Record {
            remaining_duration: w.duration.map(Time::seconds),
            periodic_state: content.known(w.effect).period.map(|_| PeriodicState {
                period_elapsed: 0.0,
                execution_count: 0,
            }),
            ..record(w.handle, w.effect, w.level, &w.stream, w.source)?
        });
    }
    let sequential = |record: &Record| {
        let effect = content.known(EffectId::of(&record.effect_class));
        effect.execution_policy == ExecutionPolicy::RunInSequence
    };
    Ok(in_document_order(records, waiting, sequential))
}

/// Active records first, then the waiting ones by queue: the queues in the order of their active
/// records. Gives each its place.
fn in_document_order(
    mut active: Vec<Record>,
    waiting: Vec<Record>,
    is_sequential: impl Fn(&Record) -> bool,
) -> Vec<Record> {
    let mut queues: BTreeMap<String, Vec<Record>> = BTreeMap::new();
    for record in waiting {
        let queue = queues.entry(record.effect_class.clone()).or_default();
        queue.push(record);
    }
    let mut behind = vec![];
    for record in active.iter_mut().filter(|r| is_sequential(r)) {
        let queue = queues.remove(&record.effect_class).unwrap_or_default();
        record.execution_policy_state = Some(QueuePlace { queue_index: 0 });
        for (place, mut next) in (1..).zip(queue) {
            next.execution_policy_state = Some(QueuePlace { queue_index: place });
            behind.push(next);
        }
    }
    active.extend(behind);
    active
}

/// Checks everything of UGAS §14.4.1 but the owner and the Current Values, for a clock at `now`. One
/// of the configurations must have all attributes of the document, and no others: a document doesn't
/// say which it is for.
fn check(
    content: &Content,
    document: &Snapshot,
    configs: &[&Config],
    now: Time,
) -> Result<(), Refused> {
    document.check_form()?;
    let configs = check_names(content, document, configs)?;

    let mut given = BTreeSet::new();
    for set in &document.attribute_sets {
        given.extend(set.attributes.iter().map(|a| AttributeId::of(&a.name)));
    }
    let mut merging = BTreeSet::new();
    for record in &document.active_effects {
        check_record(content, record, &given).or_else(|why| {
            let detail = format!("`{}` {why}", record.effect_class);
            refuse(Reason::ContentMismatch, detail)
        })?;
        let effect = content.known(EffectId::of(&record.effect_class));
        if effect.execution_policy == ExecutionPolicy::RunInMerge && !merging.insert(&effect.name) {
            let detail = format!("`{}` merges, but has two records", effect.name);
            return refuse(Reason::ContentMismatch, detail);
        }
    }
    let lacks = |config: &&Config| {
        let mut attributes = config.attributes.iter();
        let lacking = attributes.find(|(id, _)| !given.contains(id));
        lacking.map(|(_, attribute)| attribute.name.clone())
    };
    let lacking: Option<Vec<String>> = configs.iter().map(lacks).collect();
    if let Some(name) = lacking.as_deref().and_then(<[_]>::first) {
        return refuse(Reason::ContentMismatch, format!("`{name}` has no value"));
    }
    check_clock(content, document, now)
}

/// The first attribute set or attribute that this configuration doesn't have.
fn unknown_attribute(config: &Config, document: &Snapshot) -> Option<String> {
    document.attribute_sets.iter().find_map(|set| {
        let Some(has) = config.set(&set.name) else {
            return Some(format!("the attribute set `{}` doesn't exist", set.name));
        };
        let mut names = set.attributes.iter().map(|a| &a.name);
        let name = names.find(|name| !has.contains(&AttributeId::of(name)))?;
        Some(format!("the attribute `{name}` doesn't exist"))
    })
}

/// The configurations that have every attribute of the document. There is at least one.
fn check_names<'c>(
    content: &Content,
    document: &Snapshot,
    configs: &[&'c Config],
) -> Result<Vec<&'c Config>, Refused> {
    let unknown = |what: &str, name: &str| {
        let detail = format!("the {what} `{name}` doesn't exist");
        refuse(Reason::UnknownReference, detail)
    };
    let mut fitting = vec![];
    let mut why = None;
    for config in configs {
        match unknown_attribute(config, document) {
            Some(detail) => why = Some(detail),
            None => fitting.push(*config),
        }
    }
    if fitting.is_empty() {
        let detail = match why {
            Some(detail) if configs.len() == 1 => detail,
            _ => "no controller has all of its attributes".into(),
        };
        return refuse(Reason::UnknownReference, detail);
    }
    // This crate has no regions yet.
    if let Some(region) = document.regions.first() {
        return unknown("region", &region.region);
    }
    let mut effects = document.active_effects.iter().map(|r| &r.effect_class);
    if let Some(name) = effects.find(|name| content.effect(EffectId::of(name)).is_none()) {
        return unknown("effect", name);
    }
    let granted = document.granted_abilities.iter().map(|g| &g.ability_class);
    let sources = document.active_effects.iter();
    let mut abilities = granted.chain(sources.filter_map(|r| r.source_ability.as_ref()));
    if let Some(name) = abilities.find(|name| content.ability(AbilityId::of(name)).is_none()) {
        return unknown("ability", name);
    }
    for grant in &document.granted_abilities {
        if let Some(input) = &grant.input_id
            && content.input(InputId::of(input)).is_none()
        {
            return unknown("input", input);
        }
    }
    let streams = document.active_effects.iter().map(|r| &r.stream);
    let mut streams = streams.chain([&document.stream]).flatten();
    match streams.find(|stream| stream.profile != Pcg32::PROFILE) {
        Some(stream) => unknown("random generator", &stream.profile),
        None => Ok(fitting),
    }
}

/// Whether a record fits its effect.
fn check_record(
    content: &Content,
    record: &Record,
    attributes: &BTreeSet<AttributeId>,
) -> Result<(), &'static str> {
    let effect = content.known(EffectId::of(&record.effect_class));
    match (record.duration_policy, &effect.duration) {
        (DurationPolicy::Infinite, Duration::Infinite) => {}
        (DurationPolicy::HasDuration, Duration::HasDuration(length)) => {
            let length = length.at(content, record.level);
            if length.and_then(Time::duration).is_none() {
                return Err("has a duration without a usable value");
            }
        }
        _ => return Err("has another duration policy now"),
    }
    match (effect.period, record.periodic_state) {
        (None, None) => {}
        (Some(period), Some(state)) if state.period_elapsed < period.seconds => {}
        (Some(_), Some(_)) => return Err("is further than its period"),
        _ => return Err("has a period and no state for it, or the other way around"),
    }
    let sequential = effect.execution_policy == ExecutionPolicy::RunInSequence;
    if sequential != record.execution_policy_state.is_some() {
        return Err("has a queue and no place in it, or the other way around");
    }
    if effect.calculations.is_empty() == record.stream.is_some() {
        return Err("draws and has no random stream, or the other way around");
    }
    if !record.is_waiting() && record.grant_handles.len() != effect.granted_abilities.len() {
        return Err("grants another number of abilities now");
    }
    if !effect.has_magnitudes(content, record.level, |id| attributes.contains(&id)) {
        return Err("has a magnitude without a value");
    }
    Ok(())
}

/// Refuses a record outside the window of a clock at `now` (UGAS §14.3.3): the clock must tell its
/// executions apart now, and reach back to where it began. Else they stop or pile up at one instant.
/// UGAS asks this of active records. A waiting one would start outside it, so it is refused too.
fn check_clock(content: &Content, document: &Snapshot, now: Time) -> Result<(), Refused> {
    for record in &document.active_effects {
        let effect = content.known(EffectId::of(&record.effect_class));
        let Some(period) = effect.period else {
            continue;
        };
        if !now.tells_apart(period.seconds) {
            let detail = format!(
                "the clock can't tell the executions of `{}` apart",
                effect.name
            );
            return refuse(Reason::ClockMismatch, detail);
        }
        if let Some(state) = record.periodic_state
            && state.execution_count > 0
            && Time::periods(period.seconds, state.execution_count + 1) == Time::MAX
        {
            let detail = format!("`{}` is older than the clock can count", effect.name);
            return refuse(Reason::ClockMismatch, detail);
        }
    }
    Ok(())
}

/// Gives an entity the state of a document, at the time of the world's clock. The entity must have a
/// controller already, whose configuration says which attributes and tags it has.
///
/// The document replaces the whole state of the entity: attributes, effects and abilities. If it has
/// no random stream, the entity keeps its own. Abilities that run end. Nothing is applied or executed,
/// and there are no events. The effects count as the last that became active in this world.
///
/// Handles are those of the document. The entity then goes on after the last one of the document, so
/// drop those that it gave out after the save.
///
/// # Errors
/// If the document can't be loaded. Nothing has changed then.
pub fn restore(
    world: &mut World,
    entity: Entity,
    owner: &str,
    document: &Snapshot,
) -> Result<(), Refused> {
    let content = content(world);
    let mut controllers = world.write::<Controller>();
    let mut clock = world.resource_mut::<Clock>();
    let Some(gc) = controllers.get_mut(entity) else {
        return refuse(Reason::UnknownReference, "the entity has no controller");
    };
    let Some(config) = content.controller(gc.config) else {
        let detail = "the content lacks the configuration of the entity";
        return refuse(Reason::UnknownReference, detail);
    };
    check(&content, document, &[config], clock.now)?;
    if document.owner_actor_id != owner {
        let detail = format!("it belongs to `{}`", document.owner_actor_id);
        return refuse(Reason::UnknownReference, detail);
    }
    check_provenance(document)?;
    let restored = read(&content, entity, gc, document, &clock);
    check_values(&content, &restored, document)?;
    clock.last_rank += restored.running.len() as u64;
    *gc = restored;
    crate::validation::drop_pending(world, entity);
    notes(world).add(entity, Noted::Reset);
    Ok(())
}

/// A document can only name another entity, and this crate can't find it.
fn check_provenance(document: &Snapshot) -> Result<(), Refused> {
    let owner = &document.owner_actor_id;
    let mut records = document.active_effects.iter();
    match records.find(|r| r.instigator.as_ref().is_some_and(|name| name != owner)) {
        Some(record) => {
            let name = &record.effect_class;
            let detail = format!("`{name}` was applied by another entity");
            refuse(Reason::NotSupported, detail)
        }
        None => Ok(()),
    }
}

/// The controller of a document that was checked.
fn read(
    content: &Content,
    entity: Entity,
    old: &Controller,
    document: &Snapshot,
    clock: &Clock,
) -> Controller {
    let source = |record: &Record| Source {
        instigator: record.instigator.as_ref().map(|_| entity),
        ability: record.source_ability.as_deref().map(AbilityId::of),
    };
    let attributes = document.attribute_sets.iter().flat_map(|s| &s.attributes);
    let stream = document.stream.as_ref().and_then(load_stream);
    let mut gc = Controller {
        config: old.config,
        base: attributes
            .map(|a| (AttributeId::of(&a.name), a.base_value))
            .collect(),
        running: vec![],
        waiting: vec![],
        last_handle: document.last_effect(),
        grants: vec![],
        last_grant: document.last_grant(),
        activations: vec![],
        stream: stream.unwrap_or_else(|| old.stream.clone()),
        team: old.team,
        born: old.born,
    };
    let (waiting, active): (Vec<_>, Vec<_>) =
        document.active_effects.iter().partition(|r| r.is_waiting());
    for (rank, record) in (clock.last_rank + 1..).zip(active) {
        let handle = Handle(record.handle.0);
        let id = EffectId::of(&record.effect_class);
        let effect = content.known(id);
        let resumed = Resumed::new(effect, record, clock.now);
        // The same moments, written as for an instance that this world has seen from the start.
        let age = if resumed.age <= resumed.start {
            Time::ZERO
        } else {
            resumed.age
        };
        gc.running.push(Running {
            handle,
            effect: id,
            level: record.level,
            rank,
            start: resumed.start.since(resumed.age.since(age)),
            age,
            end: resumed.end,
            executions: record.periodic_state.map_or(0, |s| s.execution_count),
            stream: record.stream.as_ref().and_then(load_stream),
            source: source(record),
            ending: false,
        });
        let held = effect.granted_abilities.iter().zip(&record.grant_handles);
        gc.grants.extend(held.map(|(ability, grant)| Grant {
            handle: GrantHandle(grant.0),
            ability: ability.ability,
            level: ability.level,
            input: ability.input,
            source: Some(handle),
        }));
    }
    gc.grants
        .extend(document.granted_abilities.iter().map(|g| Grant {
            handle: GrantHandle(g.handle.0),
            ability: AbilityId::of(&g.ability_class),
            level: g.level,
            input: g.input_id.as_deref().map(InputId::of),
            source: None,
        }));
    gc.grants.sort_by_key(|grant| grant.handle);
    gc.waiting = in_order_of_application(waiting)
        .into_iter()
        .map(|record| Waiting {
            handle: Handle(record.handle.0),
            effect: EffectId::of(&record.effect_class),
            level: record.level,
            duration: record.remaining_duration.and_then(Time::duration),
            stream: record.stream.as_ref().and_then(load_stream),
            source: source(record),
        })
        .collect();
    gc
}

/// A document lists waiting records by queue, but the state in the order they were applied, which is
/// that of their handles. Inside a queue its places decide.
fn in_order_of_application(mut waiting: Vec<&Record>) -> Vec<&Record> {
    waiting.sort_by_key(|record| record.place());
    let mut queues: BTreeMap<&str, VecDeque<&Record>> = BTreeMap::new();
    for record in &waiting {
        let queue = queues.entry(&record.effect_class).or_default();
        queue.push_back(record);
    }
    waiting.sort_by_key(|record| record.handle);
    let next = |record: &Record| queues.get_mut(record.effect_class.as_str())?.pop_front();
    waiting.into_iter().filter_map(next).collect()
}

/// Compares the Current Values with the copies in the document.
fn check_values(content: &Content, gc: &Controller, document: &Snapshot) -> Result<(), Refused> {
    for attribute in document.attribute_sets.iter().flat_map(|s| &s.attributes) {
        let Some(copy) = attribute.current_value else {
            continue;
        };
        let current = gc.current(content, AttributeId::of(&attribute.name));
        let is_close = current.is_some_and(|current| {
            let difference = (current - copy).abs();
            difference <= TOLERANCE || difference <= TOLERANCE * copy.abs()
        });
        if !is_close {
            let detail = format!("`{}` is {current:?}, not {copy}", attribute.name);
            return refuse(Reason::ValueMismatch, detail);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UGAS §14.3.3. The remaining time is computed again from the period, because `f64` seconds
    /// from the end would differ in the last bits.
    #[test]
    fn an_end_at_an_execution_is_a_whole_number_of_periods_away() {
        let mut differ = 0;
        for period in [0.1, 0.3, 0.7, 1.3, 2.5, 1.0 / 3.0, 1.0 / 60.0, 2.0 / 7.0] {
            let schedule = Schedule {
                start: Time::ZERO,
                age: Time::ZERO,
                period,
            };
            for executions in 0..4 {
                for further in 1..40 {
                    let end = schedule.execution(executions + 1 + further);
                    let first = schedule.execution(executions);
                    let now = first.after(Time::from_seconds(period / 3.0).unwrap());
                    let (elapsed, remaining) = timers(Some(schedule), executions, Some(end), now);
                    let (elapsed, remaining) = (elapsed.unwrap(), remaining.unwrap());
                    let next = period - elapsed;
                    assert_eq!(
                        remaining,
                        next + further as f64 * period,
                        "{period} {further}"
                    );
                    differ += u32::from(remaining != end.since(now).seconds());
                }
            }
        }
        // Otherwise the end would say so by itself.
        assert!(differ > 0);
    }
}
