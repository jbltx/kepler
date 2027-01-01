//! The bodies and regions of a project's scenes, and what a region does to who is inside (UGAS
//! §17.4).
//!
//! Each placement with a position has an [`Anchor`] there. After each physics step, the anchor of a
//! body follows the body's centre. A region holds whoever's anchor is inside: the position counts,
//! not the size. Who enters gets the region's effects, then its tags, from nobody. Who leaves loses
//! what that region applied. A block system may take an entity out of every region at once, and keep
//! it out of all of them.

use std::collections::BTreeMap;

use kepler_ecs::{Entity, Resource, World};
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::{Body, Motion, Physics, Shape};
use kepler_project::Project;
use kepler_script::Gameplay;
use kepler_spatial::{Region, RegionId, Regions};
use kepler_ugas::{Anchor, EffectId, EffectSpec, Handle, Overflow, apply_from_world, remove};
use serde::{Deserialize, Serialize};

use crate::Error;

/// What each region applied to each entity inside, in the order it applied it. Leaving takes back
/// exactly these. A region is its place among the regions, which is the number in its [`RegionId`]:
/// the runtime adds them from 0 and never removes one. [`OUT`] with no handles marks an entity that
/// is kept out of every region.
///
/// It holds the marks so that a world that never keeps anybody out has the state, and the hashes, it
/// had before there were marks.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Applied(BTreeMap<(u32, Entity), Vec<Handle>>);

/// The place of no region, for the marks of [`Applied`]. Regions can't reach it: their ids stop one
/// before.
const OUT: u32 = u32::MAX;

impl Resource for Applied {
    const NAME: &str = "runtime.applied";
}

/// Physics works in `f32`. Its checks refuse what is out of its range.
#[expect(
    clippy::cast_possible_truncation,
    reason = "physics has f32, and checks the range"
)]
pub(crate) fn small(number: f64) -> f32 {
    number as f32
}

fn vector([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(small(x), small(y), small(z))
}

fn place(position: [f64; 3], rotation: Option<[f64; 4]>) -> Transform {
    let rotation = rotation.map_or(Quat::IDENTITY, |[x, y, z, w]| Quat {
        x: small(x),
        y: small(y),
        z: small(z),
        w: small(w),
    });
    Transform {
        position: vector(position),
        rotation,
    }
}

/// Adds the physics, the regions and the anchors of the scenes. `entities` holds the entity of
/// each placement, in the order of the scenes and their placements. Returns the effects of each
/// region, in the order of the regions.
pub(crate) fn build(
    project: &Project,
    entities: &[Entity],
    world: &mut World,
) -> Result<Vec<Vec<EffectId>>, Error> {
    let placements = project.game.scenes.iter().flat_map(|s| &s.placements);
    let placed: Vec<_> = placements.zip(entities.iter().copied()).collect();
    for (placement, entity) in &placed {
        if let Some(position) = placement.position {
            world.insert(*entity, Anchor { position });
        }
    }

    const _: () = assert!(kepler_project::MAX_BODIES <= kepler_physics::limits::MOST_BODIES);
    let mut physics = Physics::default();
    for body in &project.bodies {
        // The loader finds exactly one placement, with a position.
        let Some((placement, entity)) = placed
            .iter()
            .find(|(p, _)| p.instance.as_deref() == Some(body.placement.as_str()))
        else {
            return Err(Error::Body(format!("{}: no placement", body.placement)));
        };
        let position = placement.position.unwrap_or_default();
        let shape = match body.shape {
            kepler_project::Shape::Sphere { radius } => Shape::Sphere {
                radius: small(radius),
            },
            kepler_project::Shape::Box { half } => Shape::Box { half: vector(half) },
            kepler_project::Shape::Capsule { length, radius } => Shape::Capsule {
                half: small(length / 2.0),
                radius: small(radius),
            },
        };
        let motion = match body.motion {
            kepler_project::Motion::Static => Motion::Static,
            kepler_project::Motion::Dynamic => Motion::Dynamic,
        };
        let mut made = Body::new(shape, motion, Vec3::ZERO);
        made.at = place(position, placement.rotation);
        made.linear = vector(body.velocity);
        if let Some(fault) = made.fault() {
            return Err(Error::Body(format!("{}: {fault}", body.placement)));
        }
        physics.add_body(*entity, made);
    }
    world.add_part(Physics::NAME, physics);

    let mut regions = Regions::default();
    let mut effects = Vec::new();
    for region in project.game.scenes.iter().flat_map(|s| &s.regions) {
        let shape = match region.shape {
            kepler_content::Shape::Sphere { radius } => Shape::Sphere {
                radius: small(radius),
            },
            kepler_content::Shape::Box { half_extents } => Shape::Box {
                half: vector(half_extents),
            },
        };
        let at = place(region.origin, None);
        regions
            .add(Region { shape, at })
            .map_err(|e| Error::Region(format!("{}: {e}", region.name)))?;
        effects.push(region.effects.iter().copied().chain(region.tags).collect());
    }
    world.add_part(Regions::NAME, regions);
    world.set_resource(Applied::default());
    Ok(effects)
}

/// Moves the bodies one tick, and their anchors with them.
pub(crate) fn physics(world: &mut World) {
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    physics.step(&BTreeMap::new());
    for (entity, anchor) in world.write::<Anchor>().iter_mut() {
        if let Some(at) = physics.transform(entity) {
            let p = at.position;
            anchor.position = [p.x, p.y, p.z].map(f64::from);
        }
    }
}

/// Finds who is inside each region, and applies or takes back its effects.
///
/// All entries come before all exits, so a tag that two regions grant isn't gone on the way from one
/// to the other. Both go region by region as in the scenes, and in a region from the lowest entity.
pub(crate) fn regions(world: &mut World, effects: &[Vec<EffectId>]) {
    let ids: Vec<RegionId> = world.part::<Regions>(Regions::NAME).ids().collect();
    for (place, (id, effects)) in (0..).zip(ids.iter().copied().zip(effects)) {
        let crossings = {
            let mut regions = world.part_mut::<Regions>(Regions::NAME);
            let region = regions.get(id).expect("no region ever goes");
            let anchors = world.read::<Anchor>();
            let applied = world.resource::<Applied>();
            let inside = anchors
                .iter()
                .filter(|(entity, _)| !applied.0.contains_key(&(OUT, *entity)))
                .filter(|(_, anchor)| region.contains(vector(anchor.position)))
                .map(|(entity, _)| entity)
                .collect();
            regions.visit(id, inside)
        };
        for (_, entity) in crossings.entered {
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
    // UGAS tries again at the next update what fails here.
    let _ = take_back(world, &ids);
}

/// Takes back what each region applied to those who are no longer inside. Forgets the marks of
/// entities that are gone. Returns the removals that failed.
fn take_back(world: &mut World, ids: &[RegionId]) -> Vec<Overflow> {
    let mut failed = Vec::new();
    let mut all = std::mem::take(&mut world.resource_mut::<Applied>().0);
    all.retain(|(place, entity), handles| {
        let Some(id) = usize::try_from(*place).ok().and_then(|i| ids.get(i)) else {
            return world.contains(*entity);
        };
        let regions = world.part::<Regions>(Regions::NAME);
        if regions.inside(*id).contains(entity) {
            return true;
        }
        drop(regions);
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
pub(crate) fn answer(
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
        _ => return Ok(leave(world, entity)?.to_le_bytes().to_vec()),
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
fn leave(world: &mut World, entity: Entity) -> Result<u64, kepler_script::Error> {
    let ids: Vec<RegionId> = world.part::<Regions>(Regions::NAME).ids().collect();
    let mut left = 0;
    for &id in &ids {
        let mut regions = world.part_mut::<Regions>(Regions::NAME);
        let others = regions.inside(id).iter().copied();
        let others = others.filter(|e| *e != entity).collect();
        left += regions.visit(id, others).left.len() as u64;
    }
    let mut failed = take_back(world, &ids).into_iter();
    match failed.find(|overflow| overflow.target == entity) {
        Some(overflow) => Err(kepler_script::Error::Gameplay(overflow.to_string())),
        None => Ok(left),
    }
}
