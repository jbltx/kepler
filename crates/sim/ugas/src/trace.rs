//! Notes on what the runtime did and why, for tools that explain a value.
//!
//! They aren't state. No tick reads them, and a snapshot and a hash hold nothing of them. So a run
//! with notes has the same hashes as one without. A load of a snapshot leaves them as they are.

use crate::content::{Change, Operation};
use crate::controller::{Controller, GrantHandle, Handle};
use crate::runtime::{self, Runtime};
use crate::{AbilityId, AttributeId, EffectId};
use kepler_ecs::{Entity, World};
use std::cell::RefCell;
use std::num::NonZeroU32;

/// Something that happened to an entity.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub target: Entity,
    pub what: Noted,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Noted {
    /// It got a controller or loaded a save document. What was noted before doesn't count any more.
    Reset,
    /// It starts an ability. The notes of the cost and the cooldown come after this one.
    Cast {
        grant: GrantHandle,
        ability: AbilityId,
    },
    /// An effect was applied to it, also if it waits in a queue. If it merged, the handle is that of
    /// the instance that goes on.
    Applied { handle: Handle, by: AppliedBy },
    /// An execution wrote a Base Value.
    Wrote {
        handle: Handle,
        effect: EffectId,
        level: NonZeroU32,
        write: Write,
    },
}

/// What applied an effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppliedBy {
    /// A call of [`apply`](crate::apply).
    Call,
    /// A task, the cost or the cooldown of an ability.
    Ability {
        owner: Entity,
        grant: GrantHandle,
        ability: AbilityId,
    },
    /// The end of another effect on the same entity.
    Expiry { handle: Handle, effect: EffectId },
}

/// How one execution changed one Base Value: `from`, clamped, all changes in their order, clamped.
#[derive(Clone, Debug, PartialEq)]
pub struct Write {
    pub attribute: AttributeId,
    pub from: f64,
    /// If the value was out of its bounds before the changes.
    pub clamped_first: Option<Clamp>,
    pub changes: Vec<(Operation, f64)>,
    pub clamped: Option<Clamp>,
    pub to: f64,
}

/// A bound that changed a value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clamp {
    pub side: Side,
    /// The bound, and the value now.
    pub to: f64,
    /// The attribute that is the bound. `None` if it is a number.
    pub by: Option<AttributeId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Min,
    Max,
}

/// Takes notes from now on.
pub fn trace(world: &mut World) {
    runtime::notes(world).0.replace(Some(vec![]));
}

/// The notes since the last call, in the order things happened. Empty without [`trace`].
pub fn take_notes(world: &mut World) -> Vec<Note> {
    let notes = runtime::notes(world);
    let mut notes = notes.0.borrow_mut();
    notes.as_mut().map(std::mem::take).unwrap_or_default()
}

/// `None` inside if nobody asked for notes.
#[derive(Default)]
pub(crate) struct Notes(RefCell<Option<Vec<Note>>>);

impl Notes {
    pub fn add(&self, target: Entity, what: Noted) {
        if let Some(notes) = &mut *self.0.borrow_mut() {
            notes.push(Note { target, what });
        }
    }

    /// Makes what only a note needs.
    pub fn if_taken<T>(&self, make: impl FnOnce() -> T) -> Option<T> {
        self.0.borrow().as_ref().map(|_| make())
    }

    pub fn count(&self) -> usize {
        self.0.borrow().as_ref().map_or(0, Vec::len)
    }

    /// Drops all but the first `count`.
    pub fn truncate(&self, count: usize) {
        if let Some(notes) = &mut *self.0.borrow_mut() {
            notes.truncate(count);
        }
    }
}

impl Runtime<'_> {
    /// Notes how the Base Values of `target` came from those of `before`, by these changes.
    pub fn note_writes(
        &mut self,
        target: Entity,
        mut before: Controller,
        changes: &[Change],
        (handle, effect, level): (Handle, EffectId, NonZeroU32),
    ) {
        let content = self.content.clone();
        let old = before.base.clone();
        before.clamp_base(&content, changes);
        let after = self.on(target).clone();
        for (attribute, from) in old {
            let own = changes.iter().filter(|c| c.attribute == attribute);
            let own: Vec<_> = own.map(|c| (c.operation, c.magnitude)).collect();
            if own.is_empty() {
                continue;
            }
            let start = before.base[&attribute];
            let end = own.iter().fold(start, |base, (op, by)| op.write(base, *by));
            let to = after.base[&attribute];
            let write = Write {
                attribute,
                from,
                clamped_first: before.clamp(&content, attribute, from, start),
                changes: own,
                clamped: after.clamp(&content, attribute, end, to),
                to,
            };
            let what = Noted::Wrote {
                handle,
                effect,
                level,
                write,
            };
            self.notes.add(target, what);
        }
    }
}
