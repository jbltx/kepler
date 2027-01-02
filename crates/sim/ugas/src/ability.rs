//! Abilities that run: activation, tasks and cancelling (UGAS §8 and §10).
//!
//! An activation pays the cost, starts the cooldown and runs the tasks up to the first one that waits.
//! When that wait is over, it goes on, at that very time and not at the end of the tick. Everything
//! that an ability needs to go on is in the controller of its owner, so a snapshot has it.
//!
//! The order at one instant is that of UGAS §9.3 and §10.7, on all entities together: first the calls
//! from outside, as they come, then the waits that are over, then executions, then expiries. Waits go
//! on in the order they began.
//!
//! Physics stays outside. The game sets an [`Anchor`], names a target, or applies an effect to whoever
//! a projectile hit or a region holds.
//!
//! No chain is endless: tasks are a finite list, they never go back, and none of them activates an
//! ability.

use crate::content::{Affiliation, Task};
use crate::controller::{Activation, Controller, Grant, GrantHandle, Handle, Source};
use crate::runtime::{EffectSpec, EventKind, Rejected, Runtime};
use crate::trace::{AppliedBy, Noted};
use crate::validation::{AttemptId, Outcome};
use crate::{AbilityId, EffectId, InputId, TagId, Time};
use kepler_ecs::{Component, Entity, World};
use kepler_math::Pcg32;
use serde::{Deserialize, Serialize};
use std::fmt;

/// Who can be the target of a task, besides the range (UGAS §10.8).
#[derive(Clone, Copy)]
struct Filter<'a> {
    affiliation: Affiliation,
    require: &'a [TagId],
    exclude: &'a [TagId],
}

/// Where an entity is, to find targets and measure ranges. The game sets it before the tick, from its
/// physics or its transforms. Without one, only an ability without a range can hit the entity, and
/// only if the activation names it.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Anchor {
    pub position: [f64; 3],
}

impl Component for Anchor {
    const NAME: &str = "ugas.anchor";
}

impl Anchor {
    /// Not the distance itself: a square root would round, and a target right at the range counts.
    fn squared_distance(&self, other: &Self) -> f64 {
        let [x, y, z] = [0, 1, 2].map(|i| self.position[i] - other.position[i]);
        x * x + y * y + z * z
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AbilityEventKind {
    /// It paid its cost and started.
    Activated,
    /// The [`Presentation`](Task::Presentation) task with this index. Now is the time to show it.
    Presentation(usize),
    /// All of its tasks are done.
    Ended,
    Cancelled,
    /// The attempt awaits validation (UGAS §8.8.1). Nothing is paid yet.
    Pending(AttemptId),
    /// The attempt that awaited validation is over. If it is accepted, it was
    /// [`Activated`](Self::Activated) just before.
    Resolved(AttemptId, Outcome),
}

/// Something that happened to an ability.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AbilityEvent {
    pub at: Time,
    pub owner: Entity,
    pub grant: GrantHandle,
    pub ability: AbilityId,
    pub kind: AbilityEventKind,
}

/// Why an ability didn't start. Nothing has changed. The checks are in the order of UGAS §8.3.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotActivated {
    /// Also if the entity is gone or has no controller.
    NotGranted,
    /// It runs already, or an attempt of it awaits validation.
    Active,
    MissingTag,
    BlockedTag,
    /// Another ability of the entity runs and blocks it.
    BlockedByAbility,
    OnCooldown,
    CantPay,
    /// The named target is too far away, is nowhere, or is gone.
    OutOfRange,
    /// The ability may not hit the named target, or it is gone.
    WrongTarget,
    /// The cost or the cooldown can't be applied.
    Rejected(Rejected),
    /// It waits for the authority before it commits: start it with
    /// [`validation::start`](crate::validation::start).
    AwaitsValidation,
}

impl fmt::Display for NotActivated {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotGranted => "the entity doesn't have the ability",
            Self::Active => "the ability runs already",
            Self::MissingTag => "the entity lacks a required tag",
            Self::BlockedTag => "the entity has a tag that blocks the ability",
            Self::BlockedByAbility => "another ability blocks it",
            Self::OnCooldown => "the ability is on cooldown",
            Self::CantPay => "the entity can't pay the cost",
            Self::OutOfRange => "the target is out of range",
            Self::WrongTarget => "the ability can't hit this target",
            Self::Rejected(why) => return write!(f, "its cost or cooldown failed: {why}"),
            Self::AwaitsValidation => "the ability awaits the authority's validation",
        })
    }
}

impl std::error::Error for NotActivated {}

/// 0 sets no limit, just like none.
fn limit(range: Option<f64>) -> Option<f64> {
    range.filter(|range| *range > 0.0)
}

impl Runtime<'_> {
    /// The synchronous path of UGAS §8.3 and §8.4, with no attempt ID.
    fn activate(
        &mut self,
        owner: Entity,
        grant: GrantHandle,
        target: Option<Entity>,
    ) -> Result<(), NotActivated> {
        if self.awaits_validation(owner, grant) {
            return Err(NotActivated::AwaitsValidation);
        }
        self.activate_with(owner, grant, target, None)
    }

    /// Whether the ability of a grant waits for the authority before it commits. `false` if there
    /// is no such grant.
    pub(crate) fn awaits_validation(&self, owner: Entity, grant: GrantHandle) -> bool {
        let gc = self.controllers.get(owner);
        let mut grants = gc.into_iter().flat_map(|gc| gc.grants.iter());
        let grant = grants.find(|g| g.handle == grant);
        grant.is_some_and(|g| self.content.granted(g.ability).awaits_validation())
    }

    /// `stream` is the activation stream. Without one, it comes from the owner's controller stream.
    /// A client's request brings its own: that of its Seed and Sub (UGAS §9.5 rule 3).
    pub(crate) fn activate_with(
        &mut self,
        owner: Entity,
        grant: GrantHandle,
        target: Option<Entity>,
        stream: Option<Pcg32>,
    ) -> Result<(), NotActivated> {
        self.can_activate(owner, grant, target)?;
        self.attempt(owner, |runtime| {
            runtime.commit(owner, grant, target, stream)
        })
        .map_err(NotActivated::Rejected)?;

        let content = self.content.clone();
        let mut started = self.on(owner).activations.iter();
        let started = started.find(|a| a.grant == grant).map(|a| a.ability);
        let cancels = &content
            .granted(started.expect("it was just added"))
            .cancel_abilities_with;
        self.cancel_where(owner, |other| {
            other.grant != grant && content.granted(other.ability).has_one_of(cancels)
        });
        self.run_tasks(owner, grant);
        Ok(())
    }

    /// The checks of UGAS §8.3.
    pub(crate) fn can_activate(
        &self,
        owner: Entity,
        grant: GrantHandle,
        target: Option<Entity>,
    ) -> Result<(), NotActivated> {
        let content = &self.content;
        let gc = self.controllers.get(owner);
        let gc = gc.ok_or(NotActivated::NotGranted)?;
        let mut grants = gc.grants.iter();
        let grant = grants.find(|g| g.handle == grant);
        let grant = grant.ok_or(NotActivated::NotGranted)?;
        let ability = content.granted(grant.ability);
        if gc.activations.iter().any(|a| a.grant == grant.handle)
            || self.is_pending(owner, grant.handle)
        {
            return Err(NotActivated::Active);
        }
        let has = |tag| gc.tag_count(content, tag, true) > 0;
        if !ability.required_tags.iter().all(|tag| has(*tag)) {
            return Err(NotActivated::MissingTag);
        }
        if ability.blocked_tags.iter().any(|tag| has(*tag)) {
            return Err(NotActivated::BlockedTag);
        }
        let blocks = |active: &Activation| {
            let other = content.granted(active.ability);
            ability.has_one_of(&other.block_abilities_with)
        };
        if gc.activations.iter().any(blocks) {
            return Err(NotActivated::BlockedByAbility);
        }
        if let Some(cooldown) = ability.cooldown
            && let mut tags = content.known(cooldown).granted_tags.iter()
            && tags.any(|tag| has(tag.id()))
        {
            return Err(NotActivated::OnCooldown);
        }
        if let Some(cost) = ability.cost
            && !gc.affordable(
                content,
                content.known(cost),
                grant.level,
                self.is_client_of(owner),
            )
        {
            return Err(NotActivated::CantPay);
        }
        // A named target that is gone fails these two. Without a range and an affiliation the
        // ability starts anyway, and its tasks hit nobody (UGAS §10.8 rule 1).
        if let Some(target) = target {
            if !self.is_in_range(owner, target, limit(ability.max_range)) {
                return Err(NotActivated::OutOfRange);
            }
            if ability.target.is_some_and(|a| !self.fits(owner, target, a)) {
                return Err(NotActivated::WrongTarget);
            }
        }
        Ok(())
    }

    /// Pays and starts. Call it in an [`attempt`](Self::attempt).
    fn commit(
        &mut self,
        owner: Entity,
        grant: GrantHandle,
        target: Option<Entity>,
        stream: Option<Pcg32>,
    ) -> Result<(), Rejected> {
        let content = self.content.clone();
        let gc = self.on(owner);
        let mut grants = gc.grants.iter();
        let grant = *grants
            .find(|g| g.handle == grant)
            .expect("checked by the caller");
        let mut stream = stream.unwrap_or_else(|| gc.stream.derive());
        let ability = content.granted(grant.ability);
        let source = Source {
            instigator: Some(owner),
            ability: Some(grant.ability),
        };
        let cast = Noted::Cast {
            grant: grant.handle,
            ability: grant.ability,
        };
        self.notes.add(owner, cast);
        let by = AppliedBy::Ability {
            owner,
            grant: grant.handle,
            ability: grant.ability,
        };
        for effect in [ability.cost, ability.cooldown].into_iter().flatten() {
            let spec = EffectSpec {
                effect,
                level: grant.level,
            };
            // The client refuses it, and the Commit goes on (UGAS §13.7).
            if self.refuses(owner, effect) {
                self.draw_seed(effect, &mut stream);
                continue;
            }
            self.apply(owner, spec, source, by, Some(&mut stream))?;
        }
        let activation = Activation {
            grant: grant.handle,
            ability: grant.ability,
            level: grant.level,
            target,
            task: 0,
            due: Time::MAX,
            rank: 0,
            stream,
            ending: false,
        };
        self.emit_ability(owner, &activation, AbilityEventKind::Activated);
        let at = self.place(owner, grant.handle);
        self.on(owner).activations.insert(at, activation);
        Ok(())
    }

    /// Goes on after a wait. Returns the entities that may have changed.
    pub fn wake(&mut self, owner: Entity, grant: GrantHandle) -> Vec<Entity> {
        if let Some(activation) = self.activation(owner, grant) {
            activation.task += 1;
        }
        self.run_tasks(owner, grant)
    }

    fn grants_where(&self, owner: Entity, is_meant: impl Fn(&Grant) -> bool) -> Vec<GrantHandle> {
        let grants = self.controllers.get(owner).map_or(&[][..], |gc| &gc.grants);
        let meant = grants.iter().filter(|g| is_meant(g));
        meant.map(|g| g.handle).collect()
    }

    fn activation(&mut self, owner: Entity, grant: GrantHandle) -> Option<&mut Activation> {
        let mut activations = self.on(owner).activations.iter_mut();
        activations.find(|a| a.grant == grant)
    }

    /// Runs tasks up to the next one that waits, or to the end. Returns the entities that may have
    /// changed.
    fn run_tasks(&mut self, owner: Entity, grant: GrantHandle) -> Vec<Entity> {
        let content = self.content.clone();
        let mut changed = vec![owner];
        // A task can cancel its own ability, by removing the effect that granted it.
        while let Some(activation) = self.activation(owner, grant).cloned() {
            let ability = content.granted(activation.ability);
            let Some(task) = ability.tasks.get(activation.task) else {
                self.on(owner).activations.retain(|a| a.grant != grant);
                self.emit_ability(owner, &activation, AbilityEventKind::Ended);
                break;
            };
            match task {
                Task::WaitDelay(seconds) => {
                    if let Some(length) = Time::duration(*seconds) {
                        self.clock.last_rank += 1;
                        let (now, rank) = (self.clock.now, self.clock.last_rank);
                        if let Some(waiting) = self.activation(owner, grant) {
                            waiting.due = now.after(length);
                            waiting.rank = rank;
                        }
                        break;
                    }
                }
                Task::ApplyEffectToOwner(effect) => {
                    self.apply_for(owner, &activation, owner, *effect);
                }
                Task::RemoveEffectFromOwner(effect) => self.remove_all(owner, *effect),
                Task::ApplyEffectToTarget {
                    effect,
                    max_range,
                    affiliation,
                } => {
                    let affiliation = affiliation.or(ability.target).unwrap_or_default();
                    let range = limit(max_range.or(ability.max_range));
                    let filter = Filter {
                        affiliation,
                        require: &[],
                        exclude: &[],
                    };
                    if let Some(target) = self.select(owner, activation.target, filter, range) {
                        self.apply_for(owner, &activation, target, *effect);
                        changed.push(target);
                    }
                }
                Task::ApplyEffectToTagged {
                    effect,
                    max_range,
                    affiliation,
                    require,
                    exclude,
                } => {
                    let range = limit(max_range.or(ability.max_range));
                    let filter = Filter {
                        affiliation: affiliation.or(ability.target).unwrap_or_default(),
                        require,
                        exclude,
                    };
                    if let Some(target) = self.select(owner, activation.target, filter, range) {
                        self.apply_for(owner, &activation, target, *effect);
                        changed.push(target);
                    }
                }
                Task::Presentation(_) => {
                    let kind = AbilityEventKind::Presentation(activation.task);
                    self.emit_ability(owner, &activation, kind);
                }
            }
            if let Some(activation) = self.activation(owner, grant) {
                activation.task += 1;
            }
        }
        changed
    }

    /// Applies the effect of a task. If that fails, the ability still goes on (UGAS §10.8).
    fn apply_for(
        &mut self,
        owner: Entity,
        activation: &Activation,
        target: Entity,
        effect: EffectId,
    ) {
        let spec = EffectSpec {
            effect,
            level: activation.level,
        };
        let source = Source {
            instigator: Some(owner),
            ability: Some(activation.ability),
        };
        let by = AppliedBy::Ability {
            owner,
            grant: activation.grant,
            ability: activation.ability,
        };
        let mut stream = activation.stream.clone();
        let refused = self.refuses(owner, effect);
        // A prediction changes no other entity: it shows an overlay (UGAS §13.8.4).
        let overlay = self.speculating == Some(owner) && target != owner;
        if refused || overlay || !self.may_change(target) {
            // A replay changes no other entity, nor does anything change a held owner, but the seed is
            // drawn all the same (UGAS §13.8.4).
            self.draw_seed(effect, &mut stream);
            if overlay && !refused {
                self.overlays.push((activation.grant, target, spec));
            }
            if let Some(activation) = self.activation(owner, activation.grant) {
                activation.stream = stream;
            }
            return;
        }
        let result = self.apply(target, spec, source, by, Some(&mut stream));
        // Its later executions run outside any check that can unwind the prediction (UGAS §13.4).
        // A rejected one schedules none.
        self.unpredictable |= result.is_ok()
            && self.speculating == Some(target)
            && crate::prediction::defers_unpredictable_effect(&self.content, effect);
        // It has drawn from the stream even if it failed. The ability itself can be gone now.
        if let Some(activation) = self.activation(owner, activation.grant) {
            activation.stream = stream;
        }
        if let Err(why) = result {
            self.emit(target, spec, Handle(0), EventKind::Rejected(why));
        }
    }

    /// Whether the client of the owner refuses to apply an effect: one that only the authority
    /// applies (UGAS §13.7).
    fn refuses(&self, owner: Entity, effect: EffectId) -> bool {
        self.is_client_of(owner) && crate::prediction::is_authoritative_only(&self.content, effect)
    }

    /// Draws what an application of the effect would draw from the stream, and applies nothing.
    fn draw_seed(&self, effect: EffectId, stream: &mut Pcg32) {
        if self
            .content
            .effect(effect)
            .is_some_and(|e| !e.calculations.is_empty())
        {
            let _seed = stream.derive();
        }
    }

    /// Removes all instances of an effect, those that wait first, so that none of them starts.
    fn remove_all(&mut self, owner: Entity, effect: EffectId) {
        let gc = self.on(owner);
        let waiting = gc.waiting.iter().map(|w| (w.effect, w.handle));
        let running = gc.running.iter().map(|r| (r.effect, r.handle));
        let instances = waiting.chain(running).filter(|(e, _)| *e == effect);
        let instances: Vec<Handle> = instances.map(|(_, handle)| handle).collect();
        for handle in instances {
            self.remove(owner, handle)
                .expect("only the start of a waiting instance can fail");
        }
    }

    /// Cancels these abilities of an entity, in the order they started.
    pub fn cancel_where(&mut self, owner: Entity, is_meant: impl Fn(&Activation) -> bool) {
        let activations = self.on(owner).activations.iter();
        let meant = activations.filter(|a| is_meant(a)).map(|a| a.grant);
        for grant in meant.collect::<Vec<_>>() {
            self.cancel(owner, grant);
        }
    }

    /// `false` if the ability doesn't run, or is ending already.
    pub fn cancel(&mut self, owner: Entity, grant: GrantHandle) -> bool {
        let Some(activation) = self.activation(owner, grant).filter(|a| !a.ending) else {
            return false;
        };
        activation.ending = true;
        let activation = activation.clone();
        let content = self.content.clone();
        let tasks = &content.granted(activation.ability).tasks;
        // The owner still has the tags of the ability (UGAS §8.6). The current task counts too: it may
        // not have run yet, and to remove an effect twice does nothing.
        for task in tasks.iter().skip(activation.task) {
            if let Task::RemoveEffectFromOwner(effect) = task {
                self.remove_all(owner, *effect);
            }
        }
        self.on(owner).activations.retain(|a| a.grant != grant);
        self.emit_ability(owner, &activation, AbilityEventKind::Cancelled);
        true
    }

    /// The controller as if all of its abilities were cancelled now. They aren't.
    pub fn without_activations(&mut self, owner: Entity) -> Controller {
        let cancelled = self.attempt(owner, |runtime| {
            runtime.cancel_where(owner, |_| true);
            // Failing takes everything back.
            Err::<(), _>(Box::new(runtime.on(owner).clone()))
        });
        *cancelled.expect_err("it always fails")
    }

    fn emit_ability(&mut self, owner: Entity, activation: &Activation, kind: AbilityEventKind) {
        let event = AbilityEvent {
            at: self.clock.now,
            owner,
            grant: activation.grant,
            ability: activation.ability,
            kind,
        };
        self.events.abilities.push(event);
    }

    /// The one target of a task (UGAS §10.8). If the activation named one, it is that or nobody.
    fn select(
        &self,
        owner: Entity,
        named: Option<Entity>,
        filter: Filter<'_>,
        range: Option<f64>,
    ) -> Option<Entity> {
        let is_possible = |target: &Entity| {
            self.fits(owner, *target, filter.affiliation)
                && self.has_tags_of(*target, filter)
                && self.is_in_range(owner, *target, range)
        };
        if named.is_some() {
            return named.filter(is_possible);
        }
        let from = self.anchors.get(owner)?;
        let mut nearest: Option<(f64, u64, Entity)> = None;
        for (target, gc) in self.controllers.iter() {
            let Some(anchor) = self.anchors.get(target).filter(|_| is_possible(&target)) else {
                continue;
            };
            let distance = from.squared_distance(anchor);
            // Of two that are equally near, the one that was made first.
            let is_nearer = nearest.is_none_or(|(least, born, _)| {
                distance < least || (distance == least && gc.born < born)
            });
            if is_nearer && !distance.is_nan() {
                nearest = Some((distance, gc.born, target));
            }
        }
        nearest.map(|(.., target)| target)
    }

    /// Whether the tags that the target has now pass the filter.
    fn has_tags_of(&self, target: Entity, filter: Filter<'_>) -> bool {
        let Some(gc) = self.controllers.get(target) else {
            return false;
        };
        let has = |tag: &TagId| gc.tag_count(&self.content, *tag, true) > 0;
        filter.require.iter().all(has) && !filter.exclude.iter().any(has)
    }

    /// `false` if the target has no controller, whatever the affiliation.
    fn fits(&self, owner: Entity, target: Entity, affiliation: Affiliation) -> bool {
        let (Some(own), Some(other)) = (self.controllers.get(owner), self.controllers.get(target))
        else {
            return false;
        };
        affiliation.admits(own.team, other.team, owner == target)
    }

    /// Without a range nothing is measured, so an entity can be nowhere.
    fn is_in_range(&self, owner: Entity, target: Entity, range: Option<f64>) -> bool {
        let Some(range) = range else {
            return true;
        };
        // An entity without a controller isn't there for UGAS.
        if self.controllers.get(target).is_none() {
            return false;
        }
        let anchors = self.anchors.get(owner).zip(self.anchors.get(target));
        anchors.is_some_and(|(from, to)| {
            let distance = from.squared_distance(to);
            distance.is_finite() && distance <= range * range
        })
    }
}

/// Starts the ability of a grant, now: it pays the cost, starts the cooldown and runs up to the first
/// task that waits. `target` is the one that the player or the game chose. Without it, a task that
/// needs a target takes the nearest one.
///
/// A named target can be gone, now or when the wait is over. A task then hits nobody, and nothing is
/// paid back. Only an ability with a range or a [`target`](crate::content::AbilityDef::target) of its
/// own doesn't start if the target is gone already.
///
/// # Errors
/// If a check of UGAS §8.3 fails, or the cost or the cooldown can't be applied. Nothing has changed
/// then. If an effect of a task fails, that is only an event.
pub fn activate(
    world: &mut World,
    owner: Entity,
    grant: GrantHandle,
    target: Option<Entity>,
) -> Result<(), NotActivated> {
    Runtime::new(world).activate(owner, grant, target)
}

/// Starts an ability by its id: the first grant of it that can, in the order they were made.
///
/// # Errors
/// As [`activate`]. If several grants fail, it says why the last one did.
pub fn activate_by_name(
    world: &mut World,
    owner: Entity,
    ability: AbilityId,
    target: Option<Entity>,
) -> Result<GrantHandle, NotActivated> {
    let mut runtime = Runtime::new(world);
    let mut result = Err(NotActivated::NotGranted);
    for grant in runtime.grants_where(owner, |g| g.ability == ability) {
        result = runtime.activate(owner, grant, target).map(|()| grant);
        if result.is_ok() {
            break;
        }
    }
    result
}

/// An input that the player pressed: tries every grant that is bound to it, in the order they were
/// made. Returns what became of each.
pub fn trigger(
    world: &mut World,
    owner: Entity,
    input: InputId,
    target: Option<Entity>,
) -> Vec<(GrantHandle, Result<(), NotActivated>)> {
    let mut runtime = Runtime::new(world);
    let grants = runtime.grants_where(owner, |g| g.input == Some(input));
    let activate = |grant| (grant, runtime.activate(owner, grant, target));
    grants.into_iter().map(activate).collect()
}

/// Cancels the ability of a grant. The cost stays paid, the cooldown goes on, and what the ability
/// applied stays, unless one of its later tasks would have removed it. `false` if it doesn't run.
pub fn cancel(world: &mut World, owner: Entity, grant: GrantHandle) -> bool {
    let mut runtime = Runtime::new(world);
    runtime.controllers.contains(owner) && runtime.cancel(owner, grant)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{
        AbilityDef, AbilityGrant, AttributeDef, AttributeSet, Content, ControllerDef, Definitions,
        EffectDef, Magnitude, Modifier, Operation,
    };
    use crate::{AttributeId, ControllerId, add_controller, install, view};
    use std::sync::Arc;

    /// No call makes two controllers with one creation number. But that the first one found keeps
    /// a tie is what makes the choice not depend on the order of the loop, so a tie must not move
    /// it.
    #[test]
    fn a_full_tie_keeps_the_first_target_found() {
        let content = Content::new(Definitions {
            effects: vec![EffectDef {
                name: "Hit".into(),
                modifiers: vec![Modifier {
                    attribute: AttributeId::of("Health"),
                    operation: Operation::Add,
                    magnitude: Magnitude::Value(-1.0),
                    channel: None,
                }],
                ..EffectDef::default()
            }],
            controllers: vec![ControllerDef {
                name: "Body".into(),
                attribute_sets: vec![AttributeSet {
                    name: "Stats".into(),
                    attributes: vec![AttributeDef {
                        name: "Health".into(),
                        base: 10.0,
                        min: None,
                        max: None,
                    }],
                }],
                abilities: vec![AbilityGrant::new(AbilityId::of("Poke"))],
                ..ControllerDef::default()
            }],
            abilities: vec![AbilityDef {
                name: "Poke".into(),
                tasks: vec![Task::ApplyEffectToTarget {
                    effect: EffectId::of("Hit"),
                    max_range: None,
                    affiliation: None,
                }],
                ..AbilityDef::default()
            }],
            ..Definitions::default()
        });
        let mut world = World::new();
        install(&mut world, Arc::new(content.unwrap()));
        let [owner, first, second] =
            [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|position| {
                let entity = world.spawn();
                add_controller(&mut world, entity, ControllerId::of("Body"), 1).unwrap();
                world.insert(entity, Anchor { position });
                entity
            });
        for entity in [first, second] {
            world.write::<Controller>().get_mut(entity).unwrap().born = 0;
        }
        activate_by_name(&mut world, owner, AbilityId::of("Poke"), None).unwrap();
        let health = |entity| {
            view(&world, entity)
                .unwrap()
                .current(AttributeId::of("Health"))
        };
        assert_eq!([health(first), health(second)], [Some(9.0), Some(10.0)]);
    }
}
