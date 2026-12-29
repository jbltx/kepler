//! Activations that wait for the authority's decision before they commit: UGAS §8.8.1–§8.8.3, Path
//! A.
//!
//! An ability whose [`AsyncValidation`](crate::content::AsyncValidation) is `required` doesn't
//! commit when its checks pass. The authority [`start`]s it under an attempt ID, and it enters
//! `PendingConfirmation`: it pays nothing, starts no cooldown and holds no owned tags, but no other
//! attempt of its grant can start. It commits only when a successful result comes before its
//! deadline, through [`resolve`], and its checks of UGAS §8.3 pass again. Otherwise it is rejected,
//! by the result, by the recheck, by the commit or by [`expire`]. [`cancel`], [`ungrant`](crate::ungrant),
//! the removal of an effect that holds the grant, and [`teardown`] end it with `Cancelled`.
//!
//! Every exit happens once. A result, a cancel or a timeout for an attempt that isn't pending does
//! nothing, so a late message never acts on a later attempt of the same grant.
//!
//! The deadline is real time, not the simulation time of UGAS: pause and time scale don't stop it.
//! The host passes its monotonic clock, in milliseconds, to [`start`], [`resolve`] and [`expire`].
//!
//! The ability's other activations, through [`activate`](crate::activate) and the like, are refused
//! with [`NotActivated::AwaitsValidation`]. A client predicts one only if it is
//! [`predicted`](crate::content::AsyncValidation::predicted) (UGAS §8.8.4).
//!
//! A world keeps attempts if its content has such an ability, or after [`install`].

use crate::AbilityId;
use crate::ability::{AbilityEvent, AbilityEventKind, NotActivated};
use crate::controller::GrantHandle;
use crate::runtime::{Runtime, keep_attempts, keeps_attempts};
use kepler_ecs::{Component, Entity, World};
use kepler_math::Pcg32;
use serde::{Deserialize, Serialize};
use std::fmt;

/// The timeout of an ability whose [`AsyncValidation`](crate::content::AsyncValidation) names
/// none, in milliseconds.
pub const DEFAULT_TIMEOUT_MS: f64 = 5000.0;

/// How many attempt IDs an entity holds, unless [`connect`] says otherwise.
pub const DEFAULT_MAX_ATTEMPTS: u32 = 64;

/// The identity of one attempt (UGAS §8.8.1). The authority gives it, and never gives one twice to
/// an entity in an epoch. For a client's request it stands for the `(Base, Sub)` of its prediction
/// key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AttemptId(pub u64);

/// The terminal result of an attempt (UGAS §8.8.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Accepted,
    Rejected,
    Cancelled,
}

/// A request to activate a grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Request {
    pub id: AttemptId,
    pub grant: GrantHandle,
    pub target: Option<Entity>,
    /// For a client's prediction, the seed the authority assigned to its Base. The commit draws
    /// from its stream with Sub 0, as the client's prediction did (UGAS §9.5 rule 3), so both draw
    /// the same numbers. `None`: from the owner's controller stream.
    pub seed: Option<u64>,
}

/// What [`start`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Started {
    /// It awaits [`resolve`], until its deadline.
    Pending,
    /// The ability needs no validation, and it committed.
    Accepted,
    /// A check of UGAS §8.3 failed, or the commit did. Nothing has changed.
    Rejected(NotActivated),
    /// The ID is known, with this payload: a retransmission. It changed nothing. `None` while the
    /// attempt is pending, or if a restore dropped it.
    Repeated(Option<Outcome>),
}

/// Why [`start`] took no request. The ID stays free.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The entity has no controller.
    NoController,
    /// The ID is known with another grant or target.
    IdentityReused,
    /// The entity holds as many IDs as it may. See [`forget`].
    BudgetExhausted,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoController => "the entity has no controller",
            Self::IdentityReused => "request identity reused with different payload",
            Self::BudgetExhausted => "request budget exhausted",
        })
    }
}

impl std::error::Error for Refused {}

/// An attempt that awaits validation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Pending {
    id: AttemptId,
    grant: GrantHandle,
    ability: AbilityId,
    target: Option<Entity>,
    /// On the host's monotonic clock, in milliseconds.
    deadline: f64,
    order: u64,
    /// When it entered `PendingConfirmation`, among the attempts of every entity: equal deadlines
    /// expire in this order (UGAS §8.8.1). A rank of the world's clock, so it never repeats.
    entered: u64,
    /// See [`Request::seed`].
    seed: Option<u64>,
}

/// An ID that the entity holds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Known {
    id: AttemptId,
    grant: GrantHandle,
    target: Option<Entity>,
    outcome: Option<Outcome>,
    /// Its attempt order, if it started.
    order: Option<u64>,
}

/// The attempts of one entity.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Attempts {
    max: u32,
    /// The attempt order (UGAS §8.6) of the last attempt that started.
    last: u64,
    /// The attempt order of the last activation of each grant that runs, and maybe of some that
    /// ended since the last commit.
    started: Vec<(GrantHandle, u64)>,
    /// In attempt order.
    pending: Vec<Pending>,
    /// In the order they came.
    known: Vec<Known>,
}

impl Component for Attempts {
    const NAME: &str = "ugas.attempts";
}

impl Attempts {
    fn order_of(&self, grant: GrantHandle) -> u64 {
        let started = self.started.iter().find(|(g, _)| *g == grant);
        started.map_or(0, |(_, order)| *order)
    }

    fn set_order(&mut self, grant: GrantHandle, order: u64) {
        match self.started.iter_mut().find(|(g, _)| *g == grant) {
            Some(entry) => entry.1 = order,
            None => self.started.push((grant, order)),
        }
    }

    fn known_mut(&mut self, id: AttemptId) -> Option<&mut Known> {
        self.known.iter_mut().find(|k| k.id == id)
    }
}

/// The activation stream of an attempt: Sub 0 of its seed, as [`serve`](crate::prediction::serve)
/// gives a root request.
fn stream_of(seed: Option<u64>) -> Option<Pcg32> {
    seed.map(|seed| Pcg32::new(seed, 0))
}

/// One attempt or activation to end.
enum End {
    Active(GrantHandle),
    Pending(AttemptId),
}

impl Runtime<'_> {
    fn attempts_of(&mut self, owner: Entity) -> Option<&mut Attempts> {
        self.attempts.as_mut()?.get_mut(owner)
    }

    /// Whether an attempt of the grant awaits validation.
    pub(crate) fn is_pending(&self, owner: Entity, grant: GrantHandle) -> bool {
        let attempts = self.attempts.as_ref().and_then(|a| a.get(owner));
        attempts.is_some_and(|a| a.pending.iter().any(|p| p.grant == grant))
    }

    /// Where the activation of a grant that commits now goes among the activations of the owner,
    /// which are in attempt order. One that was pending keeps the place it took when it started.
    pub(crate) fn place(&mut self, owner: Entity, grant: GrantHandle) -> usize {
        let committing = self.committing.take();
        let running = self
            .controllers
            .get(owner)
            .map_or(0, |gc| gc.activations.len());
        let Some(attempts) = self.attempts.as_mut().and_then(|a| a.get_mut(owner)) else {
            return running;
        };
        let order = committing.unwrap_or_else(|| {
            attempts.last += 1;
            attempts.last
        });
        let gc = self.controllers.get(owner).expect("it commits");
        // Only grants that run need their order: this keeps the entries of retired grants out.
        let runs = |g: &GrantHandle| gc.activations.iter().any(|a| a.grant == *g);
        attempts.started.retain(|(g, _)| runs(g));
        attempts.set_order(grant, order);
        let attempts = self.attempts.as_ref().and_then(|a| a.get(owner));
        let attempts = attempts.expect("found above");
        let later = gc
            .activations
            .iter()
            .position(|a| attempts.order_of(a.grant) > order);
        later.unwrap_or(running)
    }

    /// Ends the attempts of these grants, in attempt order (UGAS §8.6): an active one is cancelled,
    /// a pending one is retired with [`Outcome::Cancelled`].
    pub(crate) fn end_attempts(&mut self, owner: Entity, grants: &[GrantHandle]) {
        let Some(attempts) = self.attempts.as_ref().and_then(|a| a.get(owner)) else {
            self.cancel_where(owner, |a| grants.contains(&a.grant));
            return;
        };
        let gc = self.controllers.get(owner);
        let activations = gc.into_iter().flat_map(|gc| gc.activations.iter());
        let active = activations.filter(|a| grants.contains(&a.grant));
        let active = active.map(|a| (attempts.order_of(a.grant), End::Active(a.grant)));
        let pending = attempts
            .pending
            .iter()
            .filter(|p| grants.contains(&p.grant));
        let pending = pending.map(|p| (p.order, End::Pending(p.id)));
        let mut ends: Vec<(u64, End)> = active.chain(pending).collect();
        // Stable: two activations of one order came before any attempt was kept.
        ends.sort_by_key(|(order, _)| *order);
        for (_, end) in ends {
            match end {
                End::Active(grant) => {
                    self.cancel(owner, grant);
                }
                End::Pending(id) => {
                    self.retire(owner, id, Outcome::Cancelled);
                }
            }
        }
    }

    /// Takes an attempt out of the pending ones, with its outcome. `None` if it isn't pending.
    fn take_pending(&mut self, owner: Entity, id: AttemptId) -> Option<Pending> {
        let attempts = self.attempts_of(owner)?;
        let at = attempts.pending.iter().position(|p| p.id == id)?;
        Some(attempts.pending.remove(at))
    }

    fn conclude(&mut self, owner: Entity, pending: &Pending, outcome: Outcome) {
        if let Some(known) = self
            .attempts_of(owner)
            .and_then(|a| a.known_mut(pending.id))
        {
            known.outcome = Some(outcome);
        }
        let kind = AbilityEventKind::Resolved(pending.id, outcome);
        self.emit_attempt(owner, pending, kind);
    }

    fn emit_attempt(&mut self, owner: Entity, pending: &Pending, kind: AbilityEventKind) {
        let event = AbilityEvent {
            at: self.clock.now,
            owner,
            grant: pending.grant,
            ability: pending.ability,
            kind,
        };
        self.events.abilities.push(event);
    }

    /// Ends a pending attempt without a commit. `false` if it isn't pending.
    fn retire(&mut self, owner: Entity, id: AttemptId, outcome: Outcome) -> bool {
        let Some(pending) = self.take_pending(owner, id) else {
            return false;
        };
        self.conclude(owner, &pending, outcome);
        true
    }
}

/// Lets a world keep attempts, though its content has no ability that awaits validation. A world
/// that loads a snapshot of this one needs it too.
pub fn install(world: &mut World) {
    keep_attempts(world);
}

/// Sets how many attempt IDs an entity holds, from now on. IDs it holds already stay. `false` if it
/// has no controller.
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn connect(world: &mut World, owner: Entity, max_attempts: u32) -> bool {
    if !attempts_on(world, owner) {
        return false;
    }
    let mut column = world.write::<Attempts>();
    column.get_mut(owner).expect("just made").max = max_attempts;
    true
}

/// Gives the entity its attempts, if it has a controller and none yet. Activations that run now came
/// before all attempts. `false` if it has no controller.
fn attempts_on(world: &mut World, owner: Entity) -> bool {
    assert!(keeps_attempts(world), "the world keeps no attempts");
    if world.read::<Attempts>().contains(owner) {
        return true;
    }
    let Some(gc) = world
        .read::<crate::controller::Controller>()
        .get(owner)
        .cloned()
    else {
        return false;
    };
    let started: Vec<(GrantHandle, u64)> = gc.activations.iter().map(|a| (a.grant, 0)).collect();
    let attempts = Attempts {
        max: DEFAULT_MAX_ATTEMPTS,
        last: 0,
        started,
        pending: vec![],
        known: vec![],
    };
    world.insert(owner, attempts);
    true
}

/// The authority starts an attempt (UGAS §8.8.3). If a check of UGAS §8.3 fails, it is rejected at
/// once and nothing changes. If the ability awaits validation, the attempt is pending until `now`
/// plus its timeout. Otherwise it commits.
///
/// A known ID with the same grant and target is a retransmission, whatever became of it.
///
/// # Errors
/// If the request can't be taken. Nothing has changed then.
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn start(
    world: &mut World,
    owner: Entity,
    request: &Request,
    now: u64,
) -> Result<Started, Refused> {
    if !attempts_on(world, owner) {
        return Err(Refused::NoController);
    }
    let mut runtime = Runtime::new(world);
    let attempts = runtime.attempts_of(owner).expect("made above");
    if let Some(known) = attempts.known.iter().find(|k| k.id == request.id) {
        return if (known.grant, known.target) == (request.grant, request.target) {
            Ok(Started::Repeated(known.outcome))
        } else {
            Err(Refused::IdentityReused)
        };
    }
    if attempts.known.len() >= attempts.max as usize {
        return Err(Refused::BudgetExhausted);
    }
    attempts.known.push(Known {
        id: request.id,
        grant: request.grant,
        target: request.target,
        outcome: None,
        order: None,
    });
    let rejected = |runtime: &mut Runtime, why| {
        let attempts = runtime.attempts_of(owner).expect("made above");
        let known = attempts.known_mut(request.id).expect("added above");
        known.outcome = Some(Outcome::Rejected);
        Ok(Started::Rejected(why))
    };
    if let Err(why) = runtime.can_activate(owner, request.grant, request.target) {
        return rejected(&mut runtime, why);
    }
    let attempts = runtime.attempts_of(owner).expect("made above");
    let order = attempts.last + 1;
    if !runtime.awaits_validation(owner, request.grant) {
        runtime.committing = Some(order);
        let stream = stream_of(request.seed);
        let activated = runtime.activate_with(owner, request.grant, request.target, stream);
        runtime.committing = None;
        if let Err(why) = activated {
            return rejected(&mut runtime, why);
        }
        let attempts = runtime.attempts_of(owner).expect("made above");
        attempts.last = order;
        let known = attempts.known_mut(request.id).expect("added above");
        known.outcome = Some(Outcome::Accepted);
        known.order = Some(order);
        return Ok(Started::Accepted);
    }
    let content = runtime.content.clone();
    let gc = runtime.controllers.get(owner).expect("checked above");
    let grant = gc.grants.iter().find(|g| g.handle == request.grant);
    let ability = grant.expect("checked above").ability;
    let validation = content.granted(ability).async_validation.as_ref();
    let timeout = validation.and_then(|v| v.timeout_ms);
    runtime.clock.last_rank += 1;
    let pending = Pending {
        id: request.id,
        grant: request.grant,
        ability,
        target: request.target,
        // Exact: a deadline that a monotonic clock can reach is far below 2^53.
        deadline: now as f64 + timeout.unwrap_or(DEFAULT_TIMEOUT_MS),
        order,
        entered: runtime.clock.last_rank,
        seed: request.seed,
    };
    runtime.emit_attempt(owner, &pending, AbilityEventKind::Pending(request.id));
    let attempts = runtime.attempts_of(owner).expect("made above");
    attempts.last = order;
    attempts.known_mut(request.id).expect("added above").order = Some(order);
    attempts.pending.push(pending);
    Ok(Started::Pending)
}

/// The validation result of a pending attempt (UGAS §8.8.3). It commits if `ok`, `now` is before the
/// deadline, the checks of UGAS §8.3 pass again and the commit does. Otherwise it is rejected, and
/// nothing is paid. `None` if the attempt isn't pending: the result is discarded.
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn resolve(
    world: &mut World,
    owner: Entity,
    id: AttemptId,
    ok: bool,
    now: u64,
) -> Option<Outcome> {
    assert!(keeps_attempts(world), "the world keeps no attempts");
    let mut runtime = Runtime::new(world);
    // Out of the pending ones first: the recheck must not see it as a conflict.
    let pending = runtime.take_pending(owner, id)?;
    let accepted = ok && (now as f64) < pending.deadline && {
        runtime.committing = Some(pending.order);
        let stream = stream_of(pending.seed);
        let activated = runtime.activate_with(owner, pending.grant, pending.target, stream);
        runtime.committing = None;
        activated.is_ok()
    };
    let outcome = if accepted {
        Outcome::Accepted
    } else {
        Outcome::Rejected
    };
    runtime.conclude(owner, &pending, outcome);
    Some(outcome)
}

/// Cancels an attempt: a pending one ends with [`Outcome::Cancelled`], and an accepted one that
/// runs is cancelled as [`cancel`](crate::cancel) does, which refunds nothing. `false` if the
/// attempt is unknown or has ended.
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn cancel(world: &mut World, owner: Entity, id: AttemptId) -> bool {
    assert!(keeps_attempts(world), "the world keeps no attempts");
    let mut runtime = Runtime::new(world);
    if runtime.retire(owner, id, Outcome::Cancelled) {
        return true;
    }
    let Some(attempts) = runtime.attempts_of(owner) else {
        return false;
    };
    let known = attempts.known.iter().find(|k| k.id == id);
    let Some((grant, Some(order))) = known.map(|k| (k.grant, k.order)) else {
        return false;
    };
    // The grant may run a later attempt by now.
    attempts.order_of(grant) == order && runtime.cancel(owner, grant)
}

/// Rejects every pending attempt whose deadline is at `now` or before, of every entity, and returns
/// them with their owners in the order it rejects them: by deadline and, for equal deadlines, in the
/// order they entered `PendingConfirmation`. That is one order for the whole world: which entity
/// owns an attempt, and when its controller was made, play no part (UGAS §8.8.1, as §9.3 rule 4).
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn expire(world: &mut World, now: u64) -> Vec<(Entity, AttemptId)> {
    assert!(keeps_attempts(world), "the world keeps no attempts");
    let mut runtime = Runtime::new(world);
    let column = runtime.attempts.as_ref().expect("checked above");
    let mut due: Vec<(f64, u64, Entity, AttemptId)> = column
        .iter()
        .flat_map(|(owner, attempts)| {
            let due = attempts.pending.iter().filter(|p| p.deadline <= now as f64);
            due.map(move |p| (p.deadline, p.entered, owner, p.id))
        })
        .collect();
    due.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    let due: Vec<(Entity, AttemptId)> =
        due.into_iter().map(|(.., owner, id)| (owner, id)).collect();
    for (owner, id) in &due {
        runtime.retire(*owner, *id, Outcome::Rejected);
    }
    due
}

/// Ends every attempt of an entity in attempt order, before the game removes its controller or the
/// entity (UGAS §8.6, owner teardown): active ones are cancelled, pending ones end with
/// [`Outcome::Cancelled`]. Its IDs stay known.
pub fn teardown(world: &mut World, owner: Entity) {
    let mut runtime = Runtime::new(world);
    let grants = runtime.controllers.get(owner).map(|gc| gc.grants.clone());
    let grants: Vec<GrantHandle> = grants.into_iter().flatten().map(|g| g.handle).collect();
    runtime.end_attempts(owner, &grants);
}

/// Frees an ID that has ended, once no message for it can come any more. `false` if it is unknown
/// or pending.
///
/// # Panics
/// If the world keeps no attempts: see [`install`].
pub fn forget(world: &mut World, owner: Entity, id: AttemptId) -> bool {
    assert!(keeps_attempts(world), "the world keeps no attempts");
    let mut column = world.write::<Attempts>();
    let Some(attempts) = column.get_mut(owner) else {
        return false;
    };
    if attempts.pending.iter().any(|p| p.id == id) {
        return false;
    }
    let before = attempts.known.len();
    attempts.known.retain(|k| k.id != id);
    attempts.known.len() < before
}

/// The pending attempts of an entity, in attempt order.
#[must_use]
pub fn pending(world: &World, owner: Entity) -> Vec<AttemptId> {
    if !keeps_attempts(world) {
        return vec![];
    }
    let column = world.read::<Attempts>();
    let attempts = column.get(owner);
    attempts.map_or(vec![], |a| a.pending.iter().map(|p| p.id).collect())
}

/// The outcome of an attempt. `None` if it is pending, unknown, or a restore dropped it.
#[must_use]
pub fn outcome(world: &World, owner: Entity, id: AttemptId) -> Option<Outcome> {
    if !keeps_attempts(world) {
        return None;
    }
    let column = world.read::<Attempts>();
    let attempts = column.get(owner)?;
    attempts.known.iter().find(|k| k.id == id)?.outcome
}

/// A restore of the entity drops its pending attempts, with no outcome and no event (UGAS §8.8.1).
/// Their IDs stay known.
pub(crate) fn drop_pending(world: &World, owner: Entity) {
    if keeps_attempts(world)
        && let Some(attempts) = world.write::<Attempts>().get_mut(owner)
    {
        attempts.pending.clear();
    }
}
