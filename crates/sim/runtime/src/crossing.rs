//! What a region does to who crosses it, apart from where the regions are (UGAS §17.4). Who enters
//! gets the region's effects, then its tags, from nobody. Who leaves loses what that region applied.
//! A block system may take an entity out of every region at once, and keep it out of all of them.
//!
//! Nothing here knows physics: [`Rooms`] says who is inside. So the browser test of `kepler-sdk`
//! runs this very file, with regions at fixed places, where Jolt can't be built.

use std::collections::BTreeMap;

use kepler_ecs::{Entity, Resource, World};
use kepler_script::Gameplay;
use kepler_ugas::{EffectId, EffectSpec, Handle, Overflow, apply_from_world, remove};
use serde::{Deserialize, Serialize};

/// What each region applied to each entity inside, in the order it applied it. Leaving takes back
/// exactly these. A region is its place among the regions, from 0: regions are never removed.
/// [`OUT`] with no handles marks an entity that is kept out of every region.
///
/// It holds the marks so that a world that never keeps anybody out has the state, and the hashes, it
/// had before there were marks.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Applied(BTreeMap<(u32, Entity), Vec<Handle>>);

/// The place of no region, for the marks of [`Applied`]. Regions can't reach it: their places stop
/// one before.
const OUT: u32 = u32::MAX;

impl Resource for Applied {
    const NAME: &str = "runtime.applied";
}

impl Applied {
    /// Whether a block system keeps `entity` out of every region.
    pub(crate) fn keeps_out(&self, entity: Entity) -> bool {
        self.0.contains_key(&(OUT, entity))
    }
}

/// Who is inside each region, kept in the world.
pub(crate) trait Rooms {
    /// How many regions there are. Their places go from 0.
    fn count(world: &World) -> u32;
    /// Who was inside the region at `place` after its last visit, the lowest entity first.
    fn inside(world: &World, place: u32) -> Vec<Entity>;
    /// Sets who is inside the region at `place`. Returns who entered, the lowest first, and how many
    /// left.
    fn visit(world: &mut World, place: u32, inside: Vec<Entity>) -> (Vec<Entity>, u64);
}

/// Sets who is inside the region at `place`, and gives who entered its `effects`. Call it region by
/// region, then [`settle`].
pub(crate) fn enter<R: Rooms>(
    world: &mut World,
    place: u32,
    inside: Vec<Entity>,
    effects: &[EffectId],
) {
    let (entered, _) = R::visit(world, place, inside);
    for entity in entered {
        // UGAS doesn't try again what fails here, not before the next entry.
        let applied: Vec<Handle> = effects
            .iter()
            .filter_map(|effect| apply_from_world(world, entity, EffectSpec::new(*effect)).ok())
            .map(|application| application.handle)
            .collect();
        let mut all = world.resource_mut::<Applied>();
        all.0.entry((place, entity)).or_default().extend(applied);
    }
}

/// Takes back what each region applied to those who left, after the last [`enter`]. All entries
/// come before all exits, so a tag that two regions grant isn't gone on the way from one to the
/// other.
pub(crate) fn settle<R: Rooms>(world: &mut World) {
    // UGAS tries again at the next update what fails here.
    let _ = take_back::<R>(world);
}

/// Takes back what each region applied to those who are no longer inside. Forgets the marks of
/// entities that are gone. Returns the removals that failed.
fn take_back<R: Rooms>(world: &mut World) -> Vec<Overflow> {
    let inside: Vec<Vec<Entity>> = (0..R::count(world)).map(|p| R::inside(world, p)).collect();
    let mut failed = Vec::new();
    let mut all = std::mem::take(&mut world.resource_mut::<Applied>().0);
    all.retain(|(place, entity), handles| {
        let Some(inside) = usize::try_from(*place).ok().and_then(|i| inside.get(i)) else {
            return world.contains(*entity);
        };
        if inside.contains(entity) {
            return true;
        }
        // A removal fails if the effect that waited for this one can't start. Then it changed
        // nothing, and the next tick tries again.
        handles.retain(|handle| match remove(world, *entity, *handle) {
            Ok(_) => false,
            Err(overflow) => {
                failed.push(overflow);
                true
            }
        });
        !handles.is_empty()
    });
    world.resource_mut::<Applied>().0 = all;
    failed
}

/// What a block system does to the regions of an entity: [`Gameplay::LeaveRegions`],
/// [`Gameplay::KeepOut`] or [`Gameplay::LetIn`]. The bytes are as [`Gameplay`] says.
pub(crate) fn answer<R: Rooms>(
    world: &mut World,
    what: Gameplay,
    entity: Entity,
) -> Result<Vec<u8>, kepler_script::Error> {
    if !world.contains(entity) {
        return Err(kepler_script::Error::NoEntity(entity.to_string()));
    }
    let mark = (OUT, entity);
    let changed = match what {
        Gameplay::KeepOut => world
            .resource_mut::<Applied>()
            .0
            .insert(mark, vec![])
            .is_none(),
        Gameplay::LetIn => world.resource_mut::<Applied>().0.remove(&mark).is_some(),
        _ => return Ok(leave::<R>(world, entity)?.to_le_bytes().to_vec()),
    };
    Ok(vec![u8::from(changed)])
}

/// Takes an entity out of each region it is in, and takes back what that region applied. Returns
/// how many regions it left. Who left before and still holds what a region applied, because a
/// removal failed, gets another try: the next update would give it one anyway.
///
/// # Errors
/// If a removal from this entity fails. The system fails, so the world is as before: else the
/// entity would enter again with the old effect still on it.
fn leave<R: Rooms>(world: &mut World, entity: Entity) -> Result<u64, kepler_script::Error> {
    let mut left = 0;
    for place in 0..R::count(world) {
        let mut others = R::inside(world, place);
        others.retain(|e| *e != entity);
        left += R::visit(world, place, others).1;
    }
    let mut failed = take_back::<R>(world).into_iter();
    match failed.find(|overflow| overflow.target == entity) {
        Some(overflow) => Err(kepler_script::Error::Gameplay(overflow.to_string())),
        None => Ok(left),
    }
}
