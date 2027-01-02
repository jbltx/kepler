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
//! A predicted application to another entity changes nothing there: it is an [`Overlay`], for the
//! presentation, keyed by the node that made it (UGAS §13.8.4). It still draws its seed from the
//! activation stream. It lives as long as the speculation of its node: a confirm, a reject, a local
//! [`cancel`], the end of the window and a resynchronization take it away, and each replay makes it
//! again. The client refuses an effect marked `Gameplay.Effect.AuthoritativeOnly` and predicts the
//! rest of the activation: a refused cost or cooldown doesn't fail the Commit. No effect on the
//! client's owner grants an ability, also one that starts after a wait or a queue, and the client applies no expiration effect (UGAS §13.7): the authority's State
//! brings them.
//!
//! A node whose activation runs a calculation that isn't [`predictable`], or may run one later in a
//! step (after a wait, or in a periodic execution), is unwound, at the prediction or at a replay
//! (UGAS §13.4): the owner is as before it, it sent no event, and neither it
//! nor its descendants are replayed again. The request still goes to the authority. The cost check
//! of §8.3 on the client skips such calculations.
//!
//! A rollback and its replay send no cue of their own (UGAS §13.8.5). A looping cue gets `Remove` or
//! `Add` only where the owner stopped or started showing it, compared with before the rollback.
//!
//! [`predictable`]: crate::content::Calculation::predictable
//!
//! What this runtime doesn't predict yet goes to the authority: an ability that applies an effect to
//! another entity after it has waited, and one that awaits the authority's validation and isn't marked
//! `predicted` (UGAS §8.8.4). [`serve`] activates no ability that awaits validation: the authority
//! holds it pending with [`validation`](crate::validation).
//!
//! A request is a group of nodes (UGAS §13.8.1): a root, Sub 0, and the activations that depend on
//! it in the same frame, Sub 1, 2, … in order, each naming the Sub of its parent. They share the Base
//! and the Seed, and each draws from the stream of its own Sub. A node whose check fails, or whose
//! parent didn't apply, isn't predicted, nor are its descendants; it stays in the request all the
//! same, and its outcome is the authority's. A group has at most [`NONE`] nodes: Sub [`NONE`] names
//! no node and no stream.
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

use crate::Handle;
use crate::ability::NotActivated;
use crate::content::{Content, Task};
use crate::controller::{Controller, GrantHandle};
use crate::runtime::{CueKind, EffectSpec, EventKind};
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

/// What a client sends to the authority for one node of an input (UGAS §13.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub key: PredictionKey,
    pub grant: GrantHandle,
    pub target: Option<Entity>,
}

/// One activation of an input, for [`predict_group`]. Its Sub is its place in the group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub grant: GrantHandle,
    pub target: Option<Entity>,
    /// The Sub of the node it depends on, lower than its own. [`NONE`] for the root.
    pub parent_sub: u16,
}

/// Why a node went to the authority without a prediction. It is sent all the same.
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
    /// The node's parent wasn't predicted, so neither is the node.
    ParentIneligible,
    /// The activation ran a calculation that isn't predictable (UGAS §13.4, §9.5 rule 4), or may run
    /// one later: after a wait, or in a periodic execution. What it did is unwound, and neither it nor its descendants are predicted or replayed. Its effects
    /// sent no events.
    Unpredictable,
}

/// What a predicted node applied to an entity other than its owner: a presentation overlay, never a
/// change of that entity (UGAS §13.8.4).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overlay {
    /// The Base and the Sub of the node.
    pub base: u32,
    pub sub: u16,
    pub target: Entity,
    pub effect: crate::EffectId,
    pub level: std::num::NonZeroU32,
}

/// A node of a request that [`predict`] or [`predict_group`] made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submission {
    /// Send it once. [`group`] gives the request again to retransmit.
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
    /// The epoch has used every Base. [`reconnect`] in a new one.
    BaseExhausted,
    /// The group has no node, or more than [`NONE`].
    InvalidSubAllocation,
    /// The root names a parent, or a dependent names none or one that isn't before it.
    InvalidParent,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotConnected => "the entity doesn't predict",
            Self::Backpressure => "request budget exhausted",
            Self::BaseExhausted => "invalid or exhausted Base",
            Self::InvalidSubAllocation => "invalid Sub allocation",
            Self::InvalidParent => "invalid parent",
        })
    }
}

impl std::error::Error for Refused {}

/// Why [`serve`] or [`serve_group`] activated nothing. The node is rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unserved {
    /// The key names no root of a Base, or the group is malformed.
    InvalidKey,
    /// The node's parent was rejected (UGAS §13.8.4).
    ParentRejected,
    NotActivated(NotActivated),
}

impl fmt::Display for Unserved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidKey => f.write_str("invalid prediction key"),
            Self::ParentRejected => f.write_str("the parent was rejected"),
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
    /// The nodes that one frame may predict. A group that doesn't fit goes to the authority whole.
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
    /// The State is installed. `replayed` lists the Bases with a node predicted again on top of
    /// it, `dropped` the Base and Sub of each node that failed a check of UGAS §8.3 there, or was
    /// unwound there (see [`Declined::Unpredictable`]), or whose parent did, and left the journal, and `steps` the frames whose steps ran again.
    Applied {
        replayed: Vec<u32>,
        dropped: Vec<(u32, u16)>,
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
    /// A group outcome without one entry per node.
    PartialGroup,
    /// A group outcome that accepts a node whose parent it rejects (UGAS §13.8.4).
    AcceptedDescendantOfRejectedParent,
    TerminalOutcomeChanged,
    WatermarkCrossedPending,
    UnknownRequest,
    /// `CheckpointFrame` is a frame the client hasn't stepped yet: the State can't represent it.
    CheckpointBeyondClientFrame,
    /// The State is later than the client's own time, or than the time of its checkpoint frame on
    /// the client.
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
            Self::AcceptedDescendantOfRejectedParent => "accepted descendant of rejected parent",
            Self::TerminalOutcomeChanged => "terminal outcome changed",
            Self::WatermarkCrossedPending => "watermark crossed pending input",
            Self::UnknownRequest => "unknown request",
            Self::CheckpointBeyondClientFrame => "checkpoint frame beyond client frame",
            Self::CheckpointAhead => "the checkpoint is later than the client",
            Self::Overflow(overflow) => return write!(f, "the replay failed: {overflow}"),
        })
    }
}

impl std::error::Error for InvalidUpdate {}

/// Why [`reconnect`] changed nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reconnect {
    /// The entity has no controller or doesn't predict: see [`connect`].
    NotConnected,
    /// The epoch is the current one.
    EpochUnchanged,
    /// The epoch is older than the current one: its identities may still be in flight.
    EpochRetired,
}

impl fmt::Display for Reconnect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotConnected => "the entity doesn't predict",
            Self::EpochUnchanged => "epoch must change",
            Self::EpochRetired => "epoch already retired",
        })
    }
}

impl std::error::Error for Reconnect {}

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
    /// Every node, in Sub order, whether the client predicted it or not.
    nodes: Vec<Request>,
    /// One per node, once the Base is terminal.
    outcome: Option<Vec<bool>>,
}

impl Held {
    fn base(&self) -> u32 {
        self.nodes[0].key.base
    }
}

/// A node of a request, and the grant that it activates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Started {
    base: u32,
    sub: u16,
    grant: GrantHandle,
}

impl Started {
    fn of(request: &Request) -> Self {
        Self {
            base: request.key.base,
            sub: request.key.sub,
            grant: request.grant,
        }
    }
}

/// Which node started the running activation of each grant, for the nodes that the client knows.
/// An activation has no key, and a grant runs at most once at a time: this tells a cancelled node's
/// activation from a later one of the same grant.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Runs(Vec<Started>);

impl Runs {
    fn started(&mut self, node: Started) {
        self.0.retain(|r| r.grant != node.grant);
        self.0.push(node);
    }

    fn owner(&self, grant: GrantHandle) -> Option<Started> {
        self.0.iter().find(|r| r.grant == grant).copied()
    }

    fn holds(&self, node: &Started) -> bool {
        self.0.contains(node)
    }

    /// Forgets the grants that don't run in this controller.
    fn of(mut self, controller: &Controller) -> Self {
        let runs = |grant| controller.activations.iter().any(|a| a.grant == grant);
        self.0.retain(|r| runs(r.grant));
        self
    }
}

/// A prediction that a replay runs again.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Entry {
    /// When the client made it.
    at: Time,
    /// Its local time, in milliseconds.
    local: u64,
    /// The nodes that still apply, in Sub order: never empty, and never one without its parent.
    nodes: Vec<Request>,
}

impl Entry {
    fn base(&self) -> u32 {
        self.nodes[0].key.base
    }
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
    /// The cancelled nodes, until the watermark passes their Base and the State of an accepted
    /// update no longer runs them.
    #[serde(default)]
    cancelled: Vec<Started>,
    /// Of the owner now.
    #[serde(default)]
    runs: Runs,
    /// Of the baseline.
    #[serde(default)]
    baseline_runs: Runs,
    /// Of the State of the last accepted update.
    #[serde(default)]
    state_runs: Runs,
    /// Of the speculation, by Base and Sub.
    #[serde(default)]
    overlays: Vec<Overlay>,
}

impl Component for Predictor {
    const NAME: &str = "ugas.prediction";
}

impl Predictor {
    fn held(&self, base: u32) -> Option<&Held> {
        self.requests.iter().find(|h| h.base() == base)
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
            if group.accepted.len() != held.nodes.len() {
                return Err(InvalidUpdate::PartialGroup);
            }
            let rejected_parent = held.nodes.iter().zip(&group.accepted).any(|(node, ok)| {
                let parent = group.accepted.get(usize::from(node.key.parent_sub));
                *ok && parent == Some(&false)
            });
            if rejected_parent {
                return Err(InvalidUpdate::AcceptedDescendantOfRejectedParent);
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
        if update.checkpoint > self.frame {
            return Err(InvalidUpdate::CheckpointBeyondClientFrame);
        }
        let frame = self.time_of(update.checkpoint, now);
        if update.state.at > now || frame.is_some_and(|at| update.state.at > at) {
            return Err(InvalidUpdate::CheckpointAhead);
        }
        Ok(())
    }

    /// Takes the outcomes, the revision and the watermark of a valid update.
    fn accept(&mut self, update: &Update) {
        for group in &update.outcomes {
            let base = group.base;
            if let Some(held) = self.requests.iter_mut().find(|h| h.base() == base) {
                held.outcome = Some(group.accepted.clone());
            }
        }
        self.revision = update.revision;
        self.watermark = update.resolved_through;
        self.state_runs = self.runs_of(update);
        let watermark = self.watermark;
        self.requests.retain(|h| h.base() > watermark);
        // A State that still runs a cancelled node ends it again, so its record stays.
        let state = &self.state_runs;
        self.cancelled
            .retain(|c| c.base > watermark || state.holds(c));
    }

    /// Which node started each activation of the update's State: the newest node of its grant that
    /// the State holds, accepted or included, or the one of the State before. A later node of a
    /// grant starts after an earlier one.
    fn runs_of(&self, update: &Update) -> Runs {
        let holds = |held: &Held, sub: usize| match &held.outcome {
            Some(accepted) => accepted[sub],
            None => update.included.contains(&held.base()),
        };
        let held = self.requests.iter().flat_map(|held| {
            let nodes = held.nodes.iter().enumerate();
            let nodes = nodes.filter(move |(sub, _)| holds(held, *sub));
            nodes.map(|(_, node)| Started::of(node))
        });
        let held: Vec<Started> = held.collect();
        let mut runs = Runs::default();
        for activation in &update.state.controller.activations {
            let grant = activation.grant;
            let nodes = held.iter().copied().filter(|n| n.grant == grant);
            let nodes = nodes.chain(self.state_runs.owner(grant));
            if let Some(owner) = nodes.max_by_key(|n| (n.base, n.sub)) {
                runs.started(owner);
            }
        }
        runs
    }

    fn is_cancelled(&self, node: &Started) -> bool {
        self.cancelled.contains(node)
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
    // An overlay is made at the prediction or at a replay, not in a later step.
    let waits = ability
        .tasks
        .iter()
        .position(|t| matches!(t, Task::WaitDelay(_)));
    let after = &ability.tasks[waits.unwrap_or(ability.tasks.len())..];
    !after.iter().any(|t| {
        matches!(
            t,
            Task::ApplyEffectToTarget { .. } | Task::ApplyEffectToTagged { .. }
        )
    })
}

/// Whether an activation of the ability may run a calculation that isn't predictable later, in a
/// step: after a wait, or in a periodic execution. No check of that step can unwind the node, so
/// the node is unwound at once (UGAS §13.4). This covers the cost, the cooldown and the tasks after
/// a wait. A task before the wait is checked as it applies, with its target: see
/// [`defers_unpredictable_effect`]. The client refuses an effect that only the authority applies, so
/// that one runs nothing here.
fn defers_unpredictable(content: &Content, grant: crate::AbilityId) -> bool {
    let ability = content.granted(grant);
    let unpredictable = |effect: crate::EffectId, waited: bool| {
        !is_authoritative_only(content, effect)
            && content.effect(effect).is_some_and(|e| {
                (waited || e.period.is_some()) && e.calculations.iter().any(|c| !c.predictable())
            })
    };
    let waits = ability
        .tasks
        .iter()
        .position(|t| matches!(t, Task::WaitDelay(_)));
    let after = &ability.tasks[waits.unwrap_or(ability.tasks.len())..];
    let tasks = after.iter().filter_map(|task| match task {
        Task::ApplyEffectToOwner(effect)
        | Task::ApplyEffectToTarget { effect, .. }
        | Task::ApplyEffectToTagged { effect, .. } => Some((*effect, true)),
        Task::WaitDelay(_) | Task::RemoveEffectFromOwner(_) | Task::Presentation(_) => None,
    });
    let paid = [ability.cost, ability.cooldown].into_iter().flatten();
    paid.map(|effect| (effect, false))
        .chain(tasks)
        .any(|(effect, waited)| unpredictable(effect, waited))
}

/// Whether an effect that a prediction applies to its owner runs a calculation that isn't
/// predictable in a later periodic execution (UGAS §13.4). One that a prediction shows only as an
/// overlay on another entity, or that the client refuses, never runs here.
pub(crate) fn defers_unpredictable_effect(content: &Content, effect: crate::EffectId) -> bool {
    content
        .effect(effect)
        .is_some_and(|e| e.period.is_some() && e.calculations.iter().any(|c| !c.predictable()))
}

/// Whether only the authority applies an effect (UGAS §13.7).
pub(crate) fn is_authoritative_only(content: &Content, effect: crate::EffectId) -> bool {
    let authoritative_only = TagId::of(AUTHORITATIVE_ONLY);
    content
        .effect(effect)
        .is_some_and(|e| e.effect_tags.iter().any(|t| t.id() == authoritative_only))
}

/// The overlays of a node, from what the runtime collected while it applied.
fn overlays_of(runtime: &mut Runtime<'_>, node: &Request) -> impl Iterator<Item = Overlay> {
    let made = std::mem::take(&mut runtime.overlays);
    let (base, sub) = (node.key.base, node.key.sub);
    made.into_iter()
        .filter(move |(grant, ..)| *grant == node.grant)
        .map(move |(_, target, spec)| Overlay {
            base,
            sub,
            target,
            effect: spec.effect,
            level: spec.level,
        })
}

/// What a replay did: the Bases with a node that applied, and the Base and Sub of each node that
/// didn't.
type Replayed = (Vec<u32>, Vec<(u32, u16)>);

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

    /// Applies the nodes of one request speculatively, in Sub order. Gives what became of each.
    fn predict(
        &mut self,
        owner: Entity,
        p: &mut Predictor,
        nodes: &[Request],
    ) -> Vec<Result<(), Declined>> {
        let whole = |why| vec![Err(why); nodes.len()];
        if !p.ready {
            return whole(Declined::NotReady);
        }
        if nodes[0].key.seed.is_none() {
            return whole(Declined::NoSeed);
        }
        if u64::from(p.actions) + nodes.len() as u64 > u64::from(p.limits.max_actions) {
            return whole(Declined::ActionBound);
        }
        let content = self.content.clone();
        let gc = self.on(owner);
        let granted = |n: &Request| gc.grants.iter().find(|g| g.handle == n.grant);
        if nodes
            .iter()
            .filter_map(granted)
            .any(|g| !is_supported(&content, g.ability))
        {
            return whole(Declined::Unsupported);
        }
        let now = self.clock.now;
        let before = p.journal.is_empty().then(|| State {
            controller: self.on(owner).clone(),
            at: now,
        });
        let before_runs = std::mem::take(&mut p.runs).of(self.on(owner));
        p.runs = before_runs.clone();
        let mut results: Vec<Result<(), Declined>> = Vec::with_capacity(nodes.len());
        for node in nodes {
            let parent = results.get(usize::from(node.key.parent_sub));
            results.push(if parent.is_some_and(Result::is_err) {
                Err(Declined::ParentIneligible)
            } else {
                let stream = Self::stream_of(node.key);
                self.speculating = Some(owner);
                self.overlays.clear();
                let result = self.activate_unwinding(owner, node, stream);
                self.speculating = None;
                if result.is_ok() {
                    p.runs.started(Started::of(node));
                    let made: Vec<Overlay> = overlays_of(self, node).collect();
                    p.overlays.extend(made);
                }
                self.overlays.clear();
                result
            });
        }
        let applied: Vec<Request> = nodes
            .iter()
            .zip(&results)
            .filter(|(_, r)| r.is_ok())
            .map(|(n, _)| *n)
            .collect();
        if applied.is_empty() {
            return results;
        }
        if before.is_some() {
            p.baseline = before;
            p.baseline_runs = before_runs;
        }
        p.actions += applied.len() as u32;
        let entry = Entry {
            at: now,
            local: p.local,
            nodes: applied,
        };
        match p.journal.last_mut() {
            Some(record) if record.frame == p.frame => record.requests.push(entry),
            _ => p.journal.push(Record {
                frame: p.frame,
                step: None,
                requests: vec![entry],
            }),
        }
        results
    }

    /// Activates a node while [`Runtime::speculating`]. One that runs a calculation that isn't
    /// predictable is unwound: the owner is as it was, and what it emitted is gone (UGAS §13.4).
    fn activate_unwinding(
        &mut self,
        owner: Entity,
        node: &Request,
        stream: Option<Pcg32>,
    ) -> Result<(), Declined> {
        let before = self.on(owner).clone();
        let effects = self.events.effects.len();
        let abilities = self.events.abilities.len();
        let notes = self.notes.count();
        self.unpredictable = false;
        let result = self.activate_with(owner, node.grant, node.target, stream);
        let unpredictable = std::mem::take(&mut self.unpredictable);
        result.map_err(Declined::Ineligible)?;
        let ability = self
            .on(owner)
            .grants
            .iter()
            .find(|g| g.handle == node.grant);
        let ability = ability.map(|g| g.ability);
        if unpredictable || ability.is_some_and(|a| defers_unpredictable(&self.content, a)) {
            *self.on(owner) = before;
            self.events.effects.truncate(effects);
            self.events.abilities.truncate(abilities);
            self.notes.truncate(notes);
            return Err(Declined::Unpredictable);
        }
        Ok(())
    }

    /// The looping cues that an owner shows, each with the first active effect that shows it.
    fn shown_cues(&mut self, owner: Entity) -> Vec<(TagId, EffectSpec, Handle)> {
        let content = self.content.clone();
        let mut shown: Vec<(TagId, EffectSpec, Handle)> = vec![];
        for running in &self.on(owner).running {
            for cue in &content.known(running.effect).cues {
                if shown.iter().all(|(tag, ..)| *tag != cue.id()) {
                    let spec = EffectSpec {
                        effect: running.effect,
                        level: running.level,
                    };
                    shown.push((cue.id(), spec, running.handle));
                }
            }
        }
        shown
    }

    /// Runs a rollback of the owner, and its replay if it has one. They send no cue of their own:
    /// a looping cue gets `Remove` or `Add` only where the owner stopped or started showing it,
    /// compared with before (UGAS §13.8.5).
    fn rolling_back<T>(&mut self, owner: Entity, rollback: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.shown_cues(owner);
        let from = self.events.effects.len();
        let result = rollback(self);
        let mut kept = self.events.effects.split_off(from);
        // Only the owner changes. An install emits a cue where it ends a cancelled node.
        kept.retain(|e| !matches!(e.kind, EventKind::Cue { .. }));
        self.events.effects.extend(kept);
        let after = self.shown_cues(owner);
        let gone = before
            .iter()
            .filter(|(tag, ..)| after.iter().all(|a| a.0 != *tag));
        let gone: Vec<_> = gone.map(|cue| (cue, CueKind::Remove)).collect();
        let new = after
            .iter()
            .filter(|(tag, ..)| before.iter().all(|b| b.0 != *tag));
        for ((tag, spec, handle), kind) in gone.into_iter().chain(new.map(|c| (c, CueKind::Add))) {
            let cue = EventKind::Cue { kind, tag: *tag };
            self.emit(owner, *spec, *handle, cue);
        }
        result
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
                p.baseline_runs = std::mem::take(&mut p.runs).of(self.on(owner));
                p.runs = p.baseline_runs.clone();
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

    /// Puts the controller of a State on the owner, and ends each cancelled node that it runs, as
    /// `runs` says. Gives the controller, and which node started each of its activations.
    fn install(
        &mut self,
        owner: Entity,
        state: &State,
        runs: &Runs,
        cancelled: &[Started],
    ) -> (Controller, Runs) {
        let mut controller = state.controller.clone();
        self.rerank(&mut controller);
        let runs = runs.clone().of(&controller);
        *self.on(owner) = controller;
        for node in cancelled.iter().filter(|c| runs.holds(c)) {
            self.cancel(owner, node.grant);
        }
        let controller = self.on(owner).clone();
        let runs = runs.of(&controller);
        (controller, runs)
    }

    /// Puts `from` on the owner and runs the owner alone up to now, with the steps and predictions
    /// of these records on the way (UGAS §13.8.5). Each prediction is checked again. Returns the
    /// Bases of those that applied, and of the others. Nothing of the replay is an event or a note.
    /// If it fails, the owner has `from` and no prediction. `runs` is that of `from`, and becomes that
    /// of the owner.
    fn rebuild(
        &mut self,
        owner: Entity,
        from: &State,
        records: &[Record],
        runs: &mut Runs,
        cancelled: &[Started],
        overlays: &mut Vec<Overlay>,
    ) -> Result<Replayed, Overflow> {
        let now = self.clock.now;
        let effects = self.events.effects.len();
        let abilities = self.events.abilities.len();
        let notes = self.notes.count();
        let (controller, installed) = self.install(owner, from, runs, cancelled);
        *runs = installed.clone();
        self.clock.now = from.at;
        self.only = Some(owner);
        self.speculating = Some(owner);
        let result = self.replay(owner, records, now, runs, cancelled, overlays);
        self.only = None;
        self.speculating = None;
        self.overlays.clear();
        if result.is_err() {
            overlays.clear();
            // No speculation stays: only the State, with what is due still to come.
            *self.on(owner) = controller;
            *runs = installed;
        }
        *runs = std::mem::take(runs).of(self.on(owner));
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
        runs: &mut Runs,
        cancelled: &[Started],
        overlays: &mut Vec<Overlay>,
    ) -> Result<Replayed, Overflow> {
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
                // The Subs that applied: a node applies only after its parent.
                let mut applied = vec![];
                for node in &entry.nodes {
                    let key = node.key;
                    let parent = key.parent_sub == NONE || applied.contains(&key.parent_sub);
                    let stream = Self::stream_of(key);
                    self.overlays.clear();
                    if parent && self.activate_unwinding(owner, node, stream).is_ok() {
                        applied.push(key.sub);
                        let started = Started::of(node);
                        runs.started(started);
                        // A cancel ends it again: its cost and cooldown stay, and its overlays go
                        // (UGAS §8.8.5, §13.8.4).
                        if cancelled.contains(&started) {
                            self.cancel(owner, node.grant);
                        } else {
                            overlays.extend(overlays_of(self, node));
                        }
                    } else {
                        dropped.push((key.base, key.sub));
                    }
                }
                if !applied.is_empty() {
                    kept.push(entry.base());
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
            let runs = &p.baseline_runs;
            (_, p.runs) = self.rolling_back(owner, |runtime| {
                runtime.install(owner, &baseline.moved(now), runs, &p.cancelled)
            });
        }
        p.journal.clear();
        p.overlays.clear();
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
        cancelled: vec![],
        runs: Runs::default(),
        baseline_runs: Runs::default(),
        state_runs: Runs::default(),
        overlays: vec![],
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
    let root = Node {
        grant,
        target,
        parent_sub: NONE,
    };
    let group = predict_group(world, owner, &[root], seed)?;
    Ok(group[0])
}

/// As [`predict`], for an input of several activations: a root and its same-frame dependents, in
/// Sub order (UGAS §13.8.1). Each node is checked when its turn comes, after its parent applied:
/// one that fails isn't predicted, nor are its descendants, and the others are. A group that doesn't
/// fit in what the frame may still predict goes to the authority whole. Every node is in the request
/// either way. Gives one submission per node, in Sub order.
///
/// # Errors
/// If there is no request to send, as with [`predict`], or the group is malformed. Nothing has
/// changed then, and no Base is used.
///
/// # Panics
/// As [`connect`].
pub fn predict_group(
    world: &mut World,
    owner: Entity,
    nodes: &[Node],
    seed: Option<u64>,
) -> Result<Vec<Submission>, Refused> {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    let p = predictors
        .get_mut(owner)
        .filter(|_| runtime.controllers.contains(owner));
    let p = p.ok_or(Refused::NotConnected)?;
    if nodes.is_empty() || nodes.len() > usize::from(NONE) {
        return Err(Refused::InvalidSubAllocation);
    }
    let parents = nodes.iter().enumerate().all(|(sub, node)| match sub {
        0 => node.parent_sub == NONE,
        _ => usize::from(node.parent_sub) < sub,
    });
    if !parents {
        return Err(Refused::InvalidParent);
    }
    if p.requests.len() >= p.limits.max_requests as usize {
        return Err(Refused::Backpressure);
    }
    let base = p.last_base.checked_add(1).ok_or(Refused::BaseExhausted)?;
    p.last_base = base;
    let requests = (0..).zip(nodes).map(|(sub, node)| Request {
        key: PredictionKey {
            epoch: p.epoch,
            base,
            sub,
            parent_sub: node.parent_sub,
            seed,
        },
        grant: node.grant,
        target: node.target,
    });
    let requests: Vec<Request> = requests.collect();
    p.requests.push(Held {
        nodes: requests.clone(),
        outcome: None,
    });
    let predicted = runtime.predict(owner, p, &requests);
    let submissions = requests.into_iter().zip(predicted);
    let submissions = submissions.map(|(request, predicted)| Submission { request, predicted });
    Ok(submissions.collect())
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
    runtime.rolling_back(owner, |runtime| reconcile(runtime, owner, p, update))
}

/// The rollback and the replay of [`update`].
fn reconcile(
    runtime: &mut Runtime<'_>,
    owner: Entity,
    p: &mut Predictor,
    update: &Update,
) -> Result<Reconciled, InvalidUpdate> {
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
        p.overlays.clear();
        // Nothing of the interval runs: the client can't vouch for it either.
        let state = update.state.moved(now);
        (_, p.runs) = runtime.install(owner, &state, &p.state_runs, &p.cancelled);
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
        let requests: Vec<Entry> = requests.filter(|e| !incorporated(e.base())).collect();
        records.push(Record {
            frame: record.frame,
            step,
            requests,
        });
    }
    p.ready = true;
    p.runs = p.state_runs.clone();
    let mut overlays = vec![];
    let rebuilt = runtime.rebuild(
        owner,
        &state,
        &records,
        &mut p.runs,
        &p.cancelled,
        &mut overlays,
    );
    p.overlays = overlays;
    match rebuilt {
        Ok((replayed, dropped)) => {
            for entry in records.iter_mut().flat_map(|r| &mut r.requests) {
                let base = entry.base();
                entry
                    .nodes
                    .retain(|n| !dropped.contains(&(base, n.key.sub)));
            }
            for record in &mut records {
                record.requests.retain(|e| !e.nodes.is_empty());
            }
            records.retain(|r| r.step.is_some() || !r.requests.is_empty());
            let steps = records.iter().filter(|r| r.step.is_some());
            let steps = steps.map(|r| r.frame).collect();
            p.baseline = (!records.is_empty()).then_some(state);
            p.baseline_runs = p.state_runs.clone();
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

/// Cancels every node of a request locally, in Sub order (UGAS §8.8.5): each one that runs ends now,
/// and its cost and cooldown stay. The cancel outlives a rollback: each replay applies the node and
/// ends it again, and so does each State the client installs that holds it. The authority still
/// decides the outcome. The record goes once the watermark has passed the Base and an accepted
/// update's State no longer holds the node.
///
/// Returns `false`, and changes nothing, if the client holds no request of that Base: the watermark
/// may have passed it.
pub fn cancel(world: &mut World, owner: Entity, base: u32) -> bool {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    let p = predictors.get_mut(owner);
    let Some(p) = p.filter(|_| runtime.controllers.contains(owner)) else {
        return false;
    };
    let Some(nodes) = p.held(base).map(|h| h.nodes.clone()) else {
        return false;
    };
    p.runs = std::mem::take(&mut p.runs).of(runtime.on(owner));
    for node in nodes {
        let node = Started::of(&node);
        if !p.is_cancelled(&node) {
            p.cancelled.push(node);
        }
        // Only its own activation: a later node may run the grant now.
        if p.runs.holds(&node) {
            runtime.cancel(owner, node.grant);
        }
    }
    p.runs = std::mem::take(&mut p.runs).of(runtime.on(owner));
    p.overlays.retain(|o| o.base != base);
    true
}

/// Retires the current epoch and starts `epoch` (UGAS §13.8.6, §8.8.1): the speculation is
/// discarded, every request identity and cancel record is gone, the watermark and the revision are
/// back to 0, and the next request is Base 1. The client predicts nothing until it accepts an update
/// of the new epoch. Its frame counts on.
///
/// # Errors
/// If `epoch` isn't newer than the current one. Nothing has changed then.
pub fn reconnect(world: &mut World, owner: Entity, epoch: u64) -> Result<(), Reconnect> {
    let mut predictors = world.write::<Predictor>();
    let mut runtime = Runtime::new(world);
    let p = predictors.get_mut(owner);
    let p = p.filter(|_| runtime.controllers.contains(owner));
    let p = p.ok_or(Reconnect::NotConnected)?;
    if epoch == p.epoch {
        return Err(Reconnect::EpochUnchanged);
    }
    if epoch < p.epoch {
        return Err(Reconnect::EpochRetired);
    }
    // The baseline may hold a cancelled node: it stays ended.
    runtime.discard(owner, p);
    p.cancelled.clear();
    // The new epoch's Bases count from 1 again: no node of the old one may be taken for them.
    p.runs = Runs::default();
    p.baseline_runs = Runs::default();
    p.state_runs = Runs::default();
    p.epoch = epoch;
    p.last_base = 0;
    p.revision = 0;
    p.watermark = 0;
    p.requests.clear();
    Ok(())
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

/// The root of the request of a Base. `None` once the watermark has passed it.
#[must_use]
pub fn request(world: &World, owner: Entity, base: u32) -> Option<Request> {
    let predictors = world.read::<Predictor>();
    predictors.get(owner)?.held(base).map(|h| h.nodes[0])
}

/// Every node of the request of a Base, in Sub order, to send it again. `None` once the watermark
/// has passed it.
#[must_use]
pub fn group(world: &World, owner: Entity, base: u32) -> Option<Vec<Request>> {
    let predictors = world.read::<Predictor>();
    predictors.get(owner)?.held(base).map(|h| h.nodes.clone())
}

/// The overlays of the speculation on other entities, by Base, then by Sub, then in the order the
/// node made them (UGAS §13.8.4). `None` if the entity doesn't predict.
#[must_use]
pub fn overlays(world: &World, owner: Entity) -> Option<Vec<Overlay>> {
    let predictors = world.read::<Predictor>();
    let mut overlays = predictors.get(owner)?.overlays.clone();
    overlays.sort_by_key(|o| (o.base, o.sub));
    Some(overlays)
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
        pending: pending.map(Held::base).collect(),
        journal: p.entries().map(Entry::base).collect(),
        records: p.journal.len(),
        frame: p.frame,
    })
}

/// The authority's side of a request (UGAS §13.4): activates the grant it names, with the activation
/// stream of the seed the authority assigned to its Base and of its Sub. Whether the result is
/// accepted is the outcome of the request. It serves a root alone: [`serve_group`] serves the rest.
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
    // The client's key is not trusted: Sub 65535 names no stream.
    if key.sub != 0 || key.parent_sub != NONE || key.base == 0 {
        return Err(Unserved::InvalidKey);
    }
    serve_node(world, owner, request, seed)
}

/// As [`serve`], for every node of a request, in Sub order (UGAS §13.8.4): a node whose parent was
/// rejected is rejected too, and activates nothing. The outcome of the group has one entry per node:
/// whether it is `Ok`.
///
/// # Errors
/// [`Unserved::InvalidKey`] if the nodes aren't one group: the Subs of one Base and epoch from 0 up,
/// in order, at most [`NONE`] of them, with a root and each parent before its node. Nothing is
/// activated then.
pub fn serve_group(
    world: &mut World,
    owner: Entity,
    nodes: &[Request],
    seed: u64,
) -> Result<Vec<Result<(), Unserved>>, Unserved> {
    let root = nodes.first().map(|n| (n.key.epoch, n.key.base));
    let shaped = nodes.iter().enumerate().all(|(sub, node)| {
        let key = node.key;
        let parent = match sub {
            0 => key.parent_sub == NONE,
            _ => usize::from(key.parent_sub) < sub,
        };
        // Bases restart in each epoch, so a Base alone doesn't name one request.
        let same = Some((key.epoch, key.base)) == root;
        same && key.base != 0 && usize::from(key.sub) == sub && parent
    });
    // Sub 65535 is `NONE`, as in `predict_group`: the last node of a longer group would have it.
    if !shaped || root.is_none() || nodes.len() > usize::from(NONE) {
        return Err(Unserved::InvalidKey);
    }
    let mut results: Vec<Result<(), Unserved>> = Vec::with_capacity(nodes.len());
    for node in nodes {
        let parent = results.get(usize::from(node.key.parent_sub));
        results.push(if parent.is_some_and(Result::is_err) {
            Err(Unserved::ParentRejected)
        } else {
            serve_node(world, owner, node, seed)
        });
    }
    Ok(results)
}

fn serve_node(
    world: &mut World,
    owner: Entity,
    request: &Request,
    seed: u64,
) -> Result<(), Unserved> {
    let stream = Pcg32::new(seed, request.key.sub);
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
                name: "Walker".into(),
                ..ControllerDef::default()
            }],
            ..Definitions::default()
        };
        let mut world = World::new();
        crate::install(&mut world, Arc::new(Content::new(definitions).unwrap()));
        let walker = world.spawn();
        crate::add_controller(&mut world, walker, ControllerId::of("Walker"), 1).unwrap();
        let state = capture(&world, walker).unwrap();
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
            cancelled: vec![],
            runs: Runs::default(),
            baseline_runs: Runs::default(),
            state_runs: Runs::default(),
            overlays: vec![],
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
