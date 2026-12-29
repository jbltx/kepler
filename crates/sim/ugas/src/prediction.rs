//! Client prediction of abilities, as UGAS §13.4–§13.8 and §8.8.4 specify it.
//!
//! The owning client of an entity [`predict`]s its own activations: each one is a [`Request`] with
//! its [`PredictionKey`], sent to the authority exactly once whether the client could predict it or
//! not. While its Base has no terminal outcome the request is pending, and what it changed is
//! speculation on top of the last confirmed state. The authority runs the request with [`serve`] and
//! answers with an [`Update`]: the outcomes of the Bases it resolved and its own [`State`] of the
//! entity, from [`capture`]. The client installs that State and replays, on the owner alone, every
//! prediction that the State doesn't hold yet (§13.5). So a confirm keeps the speculation the
//! authority agrees with, and a reject takes away the cost, the cooldown and the tags of the
//! activation, and leaves only what the authority sent.
//!
//! What this runtime doesn't predict yet goes to the authority: an ability that applies an effect to
//! another entity, one whose cost, cooldown or effects grant abilities, apply effects on expiry
//! or are marked `Gameplay.Effect.AuthoritativeOnly`, and one that awaits the authority's validation
//! and isn't marked `predicted` (UGAS §8.8.4). [`serve`] activates no ability that awaits validation:
//! the authority holds it pending with [`validation`](crate::validation). A request always has one node, Sub 0.
//!
//! An installed State and a replay rank their waits and instances after all that the client's world
//! has ranked, in the authority's order, so their ranks can differ from the authority's. Ranks only order events at one instant, and the
//! order on the owner stays that of the authority.
//!
//! The client calls [`step`] before each simulated step and [`elapse`] when only its local clock
//! moves. While it predicts, the journal holds one record per step, with the requests predicted after
//! that step (§13.8.5), and an update names the client frame of its State, so the replay runs the
//! later steps. The window of §13.8.2 runs from the oldest record: at `max_frames` steps or
//! `max_millis` of local time the speculation is discarded, and the client predicts nothing until the
//! next update it accepts. Until then the owner shows the confirmed state as it was, and nothing of it
//! runs: [`advance`](crate::advance) moves what it has due along with the clock.

use crate::ability::NotActivated;
use crate::content::{Content, Task};
use crate::controller::{Controller, GrantHandle};
use crate::runtime::{Overflow, Runtime};
use crate::{TagId, Time};
use kepler_ecs::{Column, Component, Entity, World};
use kepler_math::Pcg32;
use serde::{Deserialize, Serialize};
use std::cell::Ref;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The ParentSub of a root (UGAS §13.8.1).
pub const NONE: u16 = u16::MAX;

/// The tag that keeps an effect off every client (UGAS §13.7).
const AUTHORITATIVE_ONLY: &str = "Gameplay.Effect.AuthoritativeOnly";

/// The identity of one activation that a client requested (UGAS §13.8.1). The client and the owning
/// entity are those of the connection, so they aren't part of it here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PredictionKey {
    pub epoch: u64,
    /// 1, 2, 3, … in each epoch, one per request, with no gaps.
    pub base: u32,
    /// 0 for the root.
    pub sub: u16,
    /// [`NONE`] for the root.
    pub parent_sub: u16,
    /// The seed the authority assigned to the Base. `None` if the client has none, which keeps the
    /// request from being predicted.
    pub seed: Option<u64>,
}

/// What a client sends to the authority for one input (UGAS §13.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub key: PredictionKey,
    pub grant: GrantHandle,
    pub target: Option<Entity>,
}

/// Why a request went to the authority without a prediction. It is sent all the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declined {
    /// The client awaits a fresh State, after an invalid update.
    NotReady,
    /// The request has no seed (UGAS §13.8.1).
    NoSeed,
    /// The frame has predicted [`Limits::max_actions`] nodes already (UGAS §13.8.2).
    ActionBound,
    /// This runtime can't predict the ability yet. See the [module](self).
    Unsupported,
    /// A check of UGAS §8.3 failed on the client, or the cost or the cooldown couldn't be applied.
    Ineligible(NotActivated),
}

/// A request that [`predict`] made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submission {
    /// Send it once. [`request`] gives it again to retransmit.
    pub request: Request,
    /// `Ok` if the client applied it speculatively.
    pub predicted: Result<(), Declined>,
}

/// Why [`predict`] made no request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The entity has no controller or doesn't predict: see [`connect`].
    NotConnected,
    /// As many requests as the limit allows await the watermark (UGAS §13.8.5). Try again later.
    Backpressure,
    /// The epoch has used every Base. Renew it.
    BaseExhausted,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotConnected => "the entity doesn't predict",
            Self::Backpressure => "request budget exhausted",
            Self::BaseExhausted => "invalid or exhausted Base",
        })
    }
}

impl std::error::Error for Refused {}

/// Why [`serve`] activated nothing. The request is rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unserved {
    /// The key names no root of a Base.
    InvalidKey,
    NotActivated(NotActivated),
}

impl fmt::Display for Unserved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey => f.write_str("invalid prediction key"),
            Self::NotActivated(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for Unserved {}

/// The finite limits of a client (UGAS §13.8.2), which an adapter documents.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    /// Requests that hold their identity, from [`predict`] until the watermark passes their Base.
    pub max_requests: u32,
    /// `MaxPredictionMillis`: how long the window stays open, in milliseconds of local monotonic time.
    pub max_millis: u64,
    /// `MaxPredictionFrames`: the window closes at the step this many steps after it opened.
    pub max_frames: u32,
    /// The nodes that one frame may predict. A request that doesn't fit goes to the authority whole.
    pub max_actions: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_requests: 64,
            max_millis: 250,
            max_frames: 16,
            max_actions: 8,
        }
    }
}

/// The authority's state of one entity (UGAS §13.8.6). It holds what a prediction checkpoint holds:
/// attributes, effects with their streams, grants and the abilities that run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct State {
    controller: Controller,
    at: Time,
}

impl State {
    /// The time it represents. A client that knows the time of the checkpoint frame installs it
    /// there instead, as [`update`] says.
    #[must_use]
    pub fn at(&self) -> Time {
        self.at
    }

    /// The same State on a clock that shows `at`, if that is later: what was due some time after
    /// the State is due that time after `at`, so nothing of the interval runs.
    fn moved(&self, at: Time) -> Self {
        let length = at.since(self.at);
        let mut controller = self.controller.clone();
        controller.shift(length);
        Self {
            controller,
            at: self.at.after(length),
        }
    }
}

/// The complete outcome of one Base (UGAS §13.8.4): one entry per node, in Sub order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GroupOutcome {
    pub base: u32,
    pub accepted: Vec<bool>,
}

/// An authoritative update for the owning client (UGAS §13.8.6).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub epoch: u64,
    /// Newer than every update before it.
    pub revision: u64,
    /// Every Base up to it is terminal. 0: none.
    pub resolved_through: u32,
    pub outcomes: Vec<GroupOutcome>,
    /// The Bases that `state` holds and that have no outcome in this update.
    pub included: Vec<u32>,
    pub state: State,
    /// `CheckpointFrame`: the client frame that `state` represents, as [`step`] counts them. The
    /// client's steps after it are replayed. If the client knows the time of that frame, the State
    /// is installed then: its own time may not be later.
    pub checkpoint: u64,
    /// False if the authority can't vouch for the steps after the checkpoint. The client then shows
    /// `state` now, with nothing of the interval run and no speculation, and predicts nothing until
    /// the next update.
    pub complete_history: bool,
}

/// What [`update`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reconciled {
    /// Another epoch, or a revision that isn't newer: nothing changed.
    Ignored,
    /// The State is installed. `replayed` lists the Bases predicted again on top of it, `dropped`
    /// those that failed a check of UGAS §8.3 there and left the journal, and `steps` the frames
    /// whose steps ran again.
    Applied {
        replayed: Vec<u32>,
        dropped: Vec<u32>,
        steps: Vec<u64>,
    },
    /// The update had no complete history: its State is installed now, with nothing of the interval
    /// run and no speculation, and the client predicts nothing until the next update.
    Resynchronized,
}

/// Why an update was refused. Nothing of it was installed; speculation is discarded and the client
/// predicts nothing until a valid update comes (UGAS §13.5).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InvalidUpdate {
    DecreasingWatermark,
    WatermarkExceedsAllocated,
    UnknownOrDuplicateGroup,
    PartialGroup,
    TerminalOutcomeChanged,
    WatermarkCrossedPending,
    UnknownRequest,
    /// The State is later than the client's own time or frame, or than the time of its checkpoint
    /// frame on the client.
    CheckpointAhead,
    /// A replayed execution overflowed. The State is installed, and the speculation is gone.
    Overflow(Overflow),
}

impl fmt::Display for InvalidUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::DecreasingWatermark => "decreasing resolution watermark",
            Self::WatermarkExceedsAllocated => "resolution watermark exceeds allocated inputs",
            Self::UnknownOrDuplicateGroup => "unknown or duplicate outcome group",
            Self::PartialGroup => "partial group outcome",
            Self::TerminalOutcomeChanged => "terminal outcome changed",
            Self::WatermarkCrossedPending => "watermark crossed pending input",
            Self::UnknownRequest => "unknown request",
            Self::CheckpointAhead => "the checkpoint is later than the client",
            Self::Overflow(overflow) => return write!(f, "the replay failed: {overflow}"),
        })
    }
}

impl std::error::Error for InvalidUpdate {}

/// How a client's prediction stands, for one entity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub epoch: u64,
    /// False while the client awaits a fresh State.
    pub ready: bool,
    /// Of the last update accepted. 0: none.
    pub revision: u64,
    pub watermark: u32,
    /// Bases with no terminal outcome yet, ascending.
    pub pending: Vec<u32>,
    /// Bases of the speculation that a replay would run again, in the order they were made.
    pub journal: Vec<u32>,
    /// The records of the journal: one per step since the oldest one a replay needs.
    pub records: usize,
    /// The client's frame: the steps since [`connect`].
    pub frame: u64,
}

/// A request until the watermark passes it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Held {
    request: Request,
    /// One per node, once the Base is terminal.
    outcome: Option<Vec<bool>>,
}

/// A prediction that a replay runs again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// When the client made it.
    at: Time,
    /// Its local time, in milliseconds.
    local: u64,
    request: Request,
}

/// One frame of the journal (UGAS §13.8.5): its step, then the requests predicted after it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Record {
    frame: u64,
    /// `None` if a replay doesn't run the step: the frame has none, or a checkpoint holds it.
    step: Option<Step>,
    requests: Vec<Entry>,
}

/// When a step began.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct Step {
    /// In local time, in milliseconds.
    local: u64,
    at: Time,
}

impl Record {
    /// Where the window starts if this is the oldest record: a frame boundary and a local time.
    fn origin(&self) -> (u64, u64) {
        match self.step {
            Some(step) => (self.frame - 1, step.local),
            // A record without a step keeps a request.
            None => (self.frame, self.requests[0].local),
        }
    }
}

/// The prediction state of an owning client. It is state, so a snapshot of the client has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Predictor {
    epoch: u64,
    limits: Limits,
    last_base: u32,
    ready: bool,
    revision: u64,
    watermark: u32,
    /// The confirmed state that the journal starts from. `None` while the journal is empty.
    baseline: Option<State>,
    /// By frame.
    journal: Vec<Record>,
    /// By Base.
    requests: Vec<Held>,
    /// The steps since [`connect`].
    frame: u64,
    /// The latest local time, in milliseconds.
    local: u64,
    /// The nodes predicted in this frame.
    actions: u32,
}

impl Component for Predictor {
    const NAME: &str = "ugas.prediction";
}

impl Predictor {
    fn held(&self, base: u32) -> Option<&Held> {
        self.requests.iter().find(|h| h.request.key.base == base)
    }

    fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.journal.iter().flat_map(|r| &r.requests)
    }

    /// Whether the window has reached a limit at this frame and local time (UGAS §13.8.2). With an
    /// empty journal, it is measured from `opening`, the origin of a record about to be made.
    fn expired(&self, frame: u64, local: u64, opening: Option<(u64, u64)>) -> bool {
        let first = self.journal.first().map(Record::origin);
        let Some((first, since)) = first.or(opening) else {
            return false;
        };
        frame - first >= u64::from(self.limits.max_frames)
            || local - since >= self.limits.max_millis
    }

    /// The client's time at the end of a frame, if it knows it: when the next recorded step began,
    /// or now at the frame it is at. A client that never steps knows none.
    fn time_of(&self, frame: u64, now: Time) -> Option<Time> {
        if frame == self.frame && frame > 0 {
            return Some(now);
        }
        let next = self.journal.iter().find(|r| r.frame == frame + 1);
        next.and_then(|r| r.step).map(|step| step.at)
    }

    /// The tests of UGAS §13.5 and §13.8.6, in the order of the model's errors.
    fn validate(&self, update: &Update, now: Time) -> Result<(), InvalidUpdate> {
        let through = update.resolved_through;
        if through < self.watermark {
            return Err(InvalidUpdate::DecreasingWatermark);
        }
        if through > self.last_base {
            return Err(InvalidUpdate::WatermarkExceedsAllocated);
        }
        let mut seen = vec![];
        for group in &update.outcomes {
            let base = group.base;
            if base == 0 || base > self.last_base || seen.contains(&base) {
                return Err(InvalidUpdate::UnknownOrDuplicateGroup);
            }
            seen.push(base);
            // Retired already: a repeat need not be sent, and changes nothing.
            let Some(held) = self.held(base) else {
                continue;
            };
            if group.accepted.len() != 1 {
                return Err(InvalidUpdate::PartialGroup);
            }
            if held
                .outcome
                .as_ref()
                .is_some_and(|old| *old != group.accepted)
            {
                return Err(InvalidUpdate::TerminalOutcomeChanged);
            }
        }
        // Not `watermark + 1`: that overflows once the watermark is at the last Base.
        if (self.watermark..=through).skip(1).any(|base| {
            let terminal = self.held(base).is_some_and(|h| h.outcome.is_some());
            !terminal && !seen.contains(&base)
        }) {
            return Err(InvalidUpdate::WatermarkCrossedPending);
        }
        if update
            .included
            .iter()
            .any(|b| *b == 0 || *b > self.last_base)
        {
            return Err(InvalidUpdate::UnknownRequest);
        }
        let frame = self.time_of(update.checkpoint, now);
        if update.state.at > now
            || update.checkpoint > self.frame
            || frame.is_some_and(|at| update.state.at > at)
        {
            return Err(InvalidUpdate::CheckpointAhead);
        }
        Ok(())
    }

    /// Takes the outcomes, the revision and the watermark of a valid update.
    fn accept(&mut self, update: &Update) {
        for group in &update.outcomes {
            let base = group.base;
            if let Some(held) = self
                .requests
                .iter_mut()
                .find(|h| h.request.key.base == base)
            {
                held.outcome = Some(group.accepted.clone());
            }
        }
        self.revision = update.revision;
        self.watermark = update.resolved_through;
        let watermark = self.watermark;
        self.requests.retain(|h| h.request.key.base > watermark);
    }
}

/// Whether this runtime can predict an ability. See the [module](self).
fn is_supported(content: &Content, grant: crate::AbilityId) -> bool {
    let ability = content.granted(grant);
    // The client can't run the authority's validation (UGAS §8.8.4).
    if ability
        .async_validation
        .as_ref()
        .is_some_and(|v| v.required && !v.predicted)
    {
        return false;
    }
    let authoritative_only = TagId::of(AUTHORITATIVE_ONLY);
    let mut effects = vec![];
    effects.extend(ability.cost);
    effects.extend(ability.cooldown);
    for task in &ability.tasks {
        match task {
            Task::ApplyEffectToTarget { .. } => return false,
            Task::ApplyEffectToOwner(effect) => effects.push(*effect),
            Task::WaitDelay(_) | Task::RemoveEffectFromOwner(_) | Task::Presentation(_) => {}
        }
    }
    effects.into_iter().all(|id| {
        let effect = content.known(id);
        effect.granted_abilities.is_empty()
            && effect.expiration_effects.is_empty()
            && !effect
                .effect_tags
                .iter()
                .any(|t| t.id() == authoritative_only)
    })
}

impl Runtime<'_> {
    /// Gives the waits and instances of a controller from another world new ranks, after all that
    /// this world has ranked, in the same order. Its own ranks could be those of another entity here,
    /// and then the queue of [`Runtime::run`] would keep one of the two events.
    fn rerank(&mut self, controller: &mut Controller) {
        let ranks = controller.activations.iter().map(|a| a.rank);
        let ranks: BTreeSet<u64> = ranks
            .chain(controller.running.iter().map(|r| r.rank))
            .collect();
        let fresh: BTreeMap<u64, u64> = ranks.into_iter().zip(self.clock.last_rank + 1..).collect();
        for activation in &mut controller.activations {
            activation.rank = fresh[&activation.rank];
        }
        for running in &mut controller.running {
            running.rank = fresh[&running.rank];
        }
        self.clock.last_rank += fresh.len() as u64;
    }

    /// The activation stream of a request (UGAS §9.5 rule 3).
    fn stream_of(key: PredictionKey) -> Option<Pcg32> {
        key.seed.map(|seed| Pcg32::new(seed, key.sub))
    }

    /// Applies one request speculatively.
    fn predict(
        &mut self,
        owner: Entity,
        p: &mut Predictor,
        request: Request,
    ) -> Result<(), Declined> {
        if !p.ready {
            return Err(Declined::NotReady);
        }
        let stream = Self::stream_of(request.key).ok_or(Declined::NoSeed)?;
        if p.actions >= p.limits.max_actions {
            return Err(Declined::ActionBound);
        }
        let gc = self.on(owner);
        let ability = gc.grants.iter().find(|g| g.handle == request.grant);
        let ability = ability
            .ok_or(Declined::Ineligible(NotActivated::NotGranted))?
            .ability;
        if !is_supported(&self.content.clone(), ability) {
            return Err(Declined::Unsupported);
        }
        let now = self.clock.now;
        let before = p.journal.is_empty().then(|| State {
            controller: self.on(owner).clone(),
            at: now,
        });
        self.activate_with(owner, request.grant, request.target, Some(stream))
            .map_err(Declined::Ineligible)?;
        if before.is_some() {
            p.baseline = before;
        }
        p.actions += 1;
        let entry = Entry {
            at: now,
            local: p.local,
            request,
        };
        match p.journal.last_mut() {
            Some(record) if record.frame == p.frame => record.requests.push(entry),
            _ => p.journal.push(Record {
                frame: p.frame,
                step: None,
                requests: vec![entry],
            }),
        }
        Ok(())
    }

    /// Before a step: checks the window at the frame the step makes, and records the step.
    fn step(&mut self, owner: Entity, p: &mut Predictor, local: u64) -> bool {
        let local = local.max(p.local);
        let frame = p.frame + 1;
        // The record of this step opens the window if none is open.
        let expired = p.expired(frame, local, p.ready.then_some((p.frame, p.local)));
        if expired {
            self.discard(owner, p);
        }
        if p.ready {
            if p.journal.is_empty() {
                p.baseline = Some(State {
                    controller: self.on(owner).clone(),
                    at: self.clock.now,
                });
            }
            p.journal.push(Record {
                frame,
                step: Some(Step {
                    local: p.local,
                    at: self.clock.now,
                }),
                requests: vec![],
            });
        }
        p.frame = frame;
        p.local = local;
        p.actions = 0;
        expired
    }

    /// Only the local clock moves: checks the window at the frame it is at.
    fn elapse(&mut self, owner: Entity, p: &mut Predictor, local: u64) -> bool {
        let local = local.max(p.local);
        let expired = p.expired(p.frame, local, None);
        if expired {
            self.discard(owner, p);
        }
        p.local = local;
        expired
    }

    /// Puts the controller of a State on the owner, as it is.
    fn install(&mut self, owner: Entity, state: &State) -> Controller {
        let mut controller = state.controller.clone();
        self.rerank(&mut controller);
        *self.on(owner) = controller.clone();
        controller
    }

    /// Puts `from` on the owner and runs the owner alone up to now, with the steps and predictions
    /// of these records on the way (UGAS §13.8.5). Each prediction is checked again. Returns the
    /// Bases of those that applied, and of the others. Nothing of the replay is an event or a note.
    /// If it fails, the owner has `from` and no prediction.
    fn rebuild(
        &mut self,
        owner: Entity,
        from: &State,
        records: &[Record],
    ) -> Result<(Vec<u32>, Vec<u32>), Overflow> {
        let now = self.clock.now;
        let effects = self.events.effects.len();
        let abilities = self.events.abilities.len();
        let notes = self.notes.count();
        let controller = self.install(owner, from);
        self.clock.now = from.at;
        self.only = Some(owner);
        let result = self.replay(owner, records, now);
        self.only = None;
        if result.is_err() {
            // No speculation stays: only the State, with what is due still to come.
            *self.on(owner) = controller;
        }
        self.clock.now = now;
        self.events.effects.truncate(effects);
        self.events.abilities.truncate(abilities);
        self.notes.truncate(notes);
        result
    }

    fn replay(
        &mut self,
        owner: Entity,
        records: &[Record],
        now: Time,
    ) -> Result<(Vec<u32>, Vec<u32>), Overflow> {
        let (mut kept, mut dropped) = (vec![], vec![]);
        for (n, record) in records.iter().enumerate() {
            if record.step.is_some() {
                // The step lasts until the next one begins.
                let next = records.get(n + 1).and_then(|r| r.step);
                let end = next.map_or(now, |step| step.at);
                let end = end.max(self.clock.now);
                self.run(|due| due < end)?;
                self.clock.now = end;
            }
            for entry in &record.requests {
                // A prediction from before the State is made at its start.
                let at = entry.at.max(self.clock.now);
                self.run(|due| due < at)?;
                self.clock.now = at;
                let request = entry.request;
                let stream = Self::stream_of(request.key);
                match self.activate_with(owner, request.grant, request.target, stream) {
                    Ok(()) => kept.push(request.key.base),
                    Err(_) => dropped.push(request.key.base),
                }
            }
        }
        self.run(|due| due < now)?;
        Ok((kept, dropped))
    }

    /// Back to the baseline, with no speculation, until a valid update comes. Nothing of the time
    /// since the baseline runs: the client can't simulate ahead of it (UGAS §13.8.2).
    fn discard(&mut self, owner: Entity, p: &mut Predictor) {
        if let Some(baseline) = p.baseline.take() {
            let now = self.clock.now;
            self.install(owner, &baseline.moved(now));
        }
        p.journal.clear();
        p.ready = false;
    }
}

/// Lets a world predict. A world that loads a snapshot of a predicting world needs it too.
///
/// # Panics
/// If it was added before, or the world has no UGAS.
pub fn install(world: &mut World) {
    world.register::<Predictor>();
    crate::runtime::mark_predicts(world);
}

/// The predictors of a world, if it has [`install`]ed prediction.
pub(crate) fn predictors(world: &World) -> Option<Ref<'_, Column<Predictor>>> {
    crate::runtime::predicts(world).then(|| world.read())
}

/// Whether an owner awaits an update and shows its baseline: nothing of it runs (UGAS §13.8.2).
pub(crate) fn is_held(predictors: &Column<Predictor>, owner: Entity) -> bool {
    predictors.get(owner).is_some_and(|p| !p.ready)
}

/// The owners that [`is_held`] names.
pub(crate) fn held(predictors: &Column<Predictor>) -> Vec<Entity> {
    let held = predictors.iter().filter(|(_, p)| !p.ready);
    held.map(|(owner, _)| owner).collect()
}

/// Makes an entity's controller predict, for the owning client in a connection epoch. Its state now
/// is the confirmed one. `false` if it has no controller.
///
/// # Panics
/// If the world has no UGAS or no [`install`] of prediction.
pub fn connect(world: &mut World, owner: Entity, epoch: u64, limits: Limits) -> bool {
    if !Runtime::new(world).controllers.contains(owner) {
        return false;
    }
    let predictor = Predictor {
        epoch,
        limits,
        last_base: 0,
        ready: true,
        revision: 0,
        watermark: 0,
        baseline: None,
        journal: vec![],
        requests: vec![],
        frame: 0,
        local: 0,
        actions: 0,
    };
    world.insert(owner, predictor);
    true
}

/// Makes a request to activate a grant, and predicts it if it can (UGAS §13.4): it pays the cost,
/// starts the cooldown and runs the tasks as [`activate`](crate::activate) does, with the activation
/// stream of `seed` and Sub 0. `seed` is the one the authority assigned to the next Base.
///
/// # Errors
/// If there is no request to send. Nothing has changed then.
///
/// # Panics
/// As [`connect`].
pub fn predict(
    world: &mut World,
    owner: Entity,
    grant: GrantHandle,
    target: Option<Entity>,
    seed: Option<u64>,
) -> Result<Submission, Refused> {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    let p = predictors
        .get_mut(owner)
        .filter(|_| runtime.controllers.contains(owner));
    let p = p.ok_or(Refused::NotConnected)?;
    if p.requests.len() >= p.limits.max_requests as usize {
        return Err(Refused::Backpressure);
    }
    let base = p.last_base.checked_add(1).ok_or(Refused::BaseExhausted)?;
    p.last_base = base;
    let key = PredictionKey {
        epoch: p.epoch,
        base,
        sub: 0,
        parent_sub: NONE,
        seed,
    };
    let request = Request { key, grant, target };
    p.requests.push(Held {
        request,
        outcome: None,
    });
    let predicted = runtime.predict(owner, p, request);
    Ok(Submission { request, predicted })
}

/// Reconciles the client with an authoritative update (UGAS §13.5): installs its State at the
/// client's time of the checkpoint frame, and replays the recorded steps after it and the
/// predictions the State doesn't hold. A rejected Base is gone with it. A client that doesn't know
/// the time of that frame installs the State at its own time, and runs from there.
///
/// # Errors
/// If the update is invalid. See [`InvalidUpdate`].
///
/// # Panics
/// As [`connect`].
pub fn update(
    world: &mut World,
    owner: Entity,
    update: &Update,
) -> Result<Reconciled, InvalidUpdate> {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    let p = predictors
        .get_mut(owner)
        .filter(|_| runtime.controllers.contains(owner));
    let Some(p) = p.filter(|p| update.epoch == p.epoch && update.revision > p.revision) else {
        return Ok(Reconciled::Ignored);
    };
    if let Err(why) = p.validate(update, runtime.clock.now) {
        runtime.discard(owner, p);
        return Err(why);
    }
    let now = runtime.clock.now;
    let at = p.time_of(update.checkpoint, now);
    p.accept(update);
    let journal = std::mem::take(&mut p.journal);
    if !update.complete_history {
        p.baseline = None;
        p.ready = false;
        // Nothing of the interval runs: the client can't vouch for it either.
        runtime.install(owner, &update.state.moved(now));
        return Ok(Reconciled::Resynchronized);
    }
    // The State is that of the checkpoint frame, wherever the authority's clock had it.
    let state = update.state.moved(at.unwrap_or(update.state.at));
    // No node of an incorporated Base is replayed (UGAS §13.8.6), and no step the State holds.
    let incorporated = |base: u32| {
        base <= p.watermark
            || update.included.contains(&base)
            || p.held(base).is_some_and(|h| h.outcome.is_some())
    };
    let mut records = vec![];
    for record in journal {
        let step = record.step.filter(|_| record.frame > update.checkpoint);
        let requests = record.requests.into_iter();
        let requests: Vec<Entry> = requests
            .filter(|e| !incorporated(e.request.key.base))
            .collect();
        records.push(Record {
            frame: record.frame,
            step,
            requests,
        });
    }
    p.ready = true;
    match runtime.rebuild(owner, &state, &records) {
        Ok((replayed, dropped)) => {
            for record in &mut records {
                record
                    .requests
                    .retain(|e| !dropped.contains(&e.request.key.base));
            }
            records.retain(|r| r.step.is_some() || !r.requests.is_empty());
            let steps = records.iter().filter(|r| r.step.is_some());
            let steps = steps.map(|r| r.frame).collect();
            p.baseline = (!records.is_empty()).then_some(state);
            p.journal = records;
            Ok(Reconciled::Applied {
                replayed,
                dropped,
                steps,
            })
        }
        Err(overflow) => {
            p.baseline = None;
            p.ready = false;
            Err(InvalidUpdate::Overflow(overflow))
        }
    }
}

/// Call it before each simulated step of the client, with its local monotonic time in milliseconds
/// when the step runs. It checks the window of UGAS §13.8.2 at the frame the step makes: if a limit
/// is reached, the speculation is discarded, the owner shows the confirmed state, and it predicts
/// nothing until the next update it accepts. Then the step is a record of the journal. A time before
/// the latest one counts as the latest one.
///
/// Returns whether the window expired now. `false` if the entity doesn't predict.
pub fn step(world: &mut World, owner: Entity, local: u64) -> bool {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    predictors
        .get_mut(owner)
        .is_some_and(|p| runtime.step(owner, p, local))
}

/// As [`step`], when the local clock moves and the simulation doesn't. It checks the window at the
/// frame the client is at.
pub fn elapse(world: &mut World, owner: Entity, local: u64) -> bool {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    predictors
        .get_mut(owner)
        .is_some_and(|p| runtime.elapse(owner, p, local))
}

/// The request of a Base, to send it again. `None` once the watermark has passed it.
#[must_use]
pub fn request(world: &World, owner: Entity, base: u32) -> Option<Request> {
    let predictors = world.read::<Predictor>();
    predictors.get(owner)?.held(base).map(|h| h.request)
}

/// How the prediction of an entity stands. `None` if it doesn't predict.
#[must_use]
pub fn status(world: &World, owner: Entity) -> Option<Status> {
    let predictors = world.read::<Predictor>();
    let p = predictors.get(owner)?;
    let pending = p.requests.iter().filter(|h| h.outcome.is_none());
    Some(Status {
        epoch: p.epoch,
        ready: p.ready,
        revision: p.revision,
        watermark: p.watermark,
        pending: pending.map(|h| h.request.key.base).collect(),
        journal: p.entries().map(|e| e.request.key.base).collect(),
        records: p.journal.len(),
        frame: p.frame,
    })
}

/// The authority's side of a request (UGAS §13.4): activates the grant it names, with the activation
/// stream of the seed the authority assigned to its Base and of its Sub. Whether the result is
/// accepted is the outcome of the request.
///
/// # Errors
/// As [`activate`](crate::activate).
pub fn serve(
    world: &mut World,
    owner: Entity,
    request: &Request,
    seed: u64,
) -> Result<(), Unserved> {
    let key = request.key;
    // The client's key is not trusted: this runtime serves roots only, and Sub 65535 names no stream.
    if key.sub != 0 || key.parent_sub != NONE || key.base == 0 {
        return Err(Unserved::InvalidKey);
    }
    let stream = Pcg32::new(seed, key.sub);
    let mut runtime = Runtime::new(world);
    // The authority holds it pending: see `validation`.
    if runtime.awaits_validation(owner, request.grant) {
        return Err(Unserved::NotActivated(NotActivated::AwaitsValidation));
    }
    runtime
        .activate_with(owner, request.grant, request.target, Some(stream))
        .map_err(Unserved::NotActivated)
}

/// The state of an entity, for an [`Update`]. `None` if it has no controller.
#[must_use]
pub fn capture(world: &World, owner: Entity) -> Option<State> {
    let runtime = Runtime::new(world);
    let controller = runtime.controllers.get(owner)?.clone();
    Some(State {
        controller,
        at: runtime.clock.now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ControllerId;
    use crate::content::{ControllerDef, Definitions};
    use std::sync::Arc;

    /// No public call reaches the last Base in a test: it takes `u32::MAX` requests.
    #[test]
    fn an_update_after_the_last_base_resolved_is_valid() {
        let definitions = Definitions {
            controllers: vec![ControllerDef {
                name: "Hero".into(),
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        };
        let mut world = World::new();
        crate::install(&mut world, Arc::new(Content::new(definitions).unwrap()));
        let hero = world.spawn();
        crate::add_controller(&mut world, hero, ControllerId::of("Hero"), 1).unwrap();
        let state = capture(&world, hero).unwrap();
        let p = Predictor {
            epoch: 1,
            limits: Limits::default(),
            last_base: u32::MAX,
            ready: true,
            revision: 1,
            watermark: u32::MAX,
            baseline: None,
            journal: vec![],
            requests: vec![],
            frame: 0,
            local: 0,
            actions: 0,
        };
        let now = state.at;
        let update = Update {
            epoch: 1,
            revision: 2,
            resolved_through: u32::MAX,
            outcomes: vec![],
            included: vec![],
            state,
            checkpoint: 0,
            complete_history: true,
        };
        assert_eq!(p.validate(&update, now), Ok(()));
    }
}
