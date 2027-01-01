//! The bodies and regions of a project's scenes, and what a region does to who is inside (UGAS
//! §17.4).
//!
//! Each placement with a position has an [`Anchor`] there. After each physics step, the anchor of a
//! body follows the body's centre. A region holds whoever's anchor is inside: the position counts,
//! not the size. [`crossing`] says what a region does to who enters and leaves.

use std::collections::BTreeMap;

use kepler_ecs::{Entity, World};
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::{Body, Motion, Physics, Shape};
use kepler_project::Project;
use kepler_spatial::{Region, RegionId, Regions};
use kepler_ugas::{Anchor, EffectId};

use crate::Error;
use crate::crossing::{self, Applied, Rooms};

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
/// All entries come before all exits. Both go region by region as in the scenes, and in a region
/// from the lowest entity. Whom a block system keeps out is inside no region.
pub(crate) fn regions(world: &mut World, effects: &[Vec<EffectId>]) {
    let ids: Vec<RegionId> = world.part::<Regions>(Regions::NAME).ids().collect();
    for (place, (id, effects)) in (0..).zip(ids.into_iter().zip(effects)) {
        let inside = {
            let regions = world.part::<Regions>(Regions::NAME);
            let region = regions.get(id).expect("no region ever goes");
            let anchors = world.read::<Anchor>();
            let applied = world.resource::<Applied>();
            anchors
                .iter()
                .filter(|(entity, _)| !applied.keeps_out(*entity))
                .filter(|(_, anchor)| region.contains(vector(anchor.position)))
                .map(|(entity, _)| entity)
                .collect()
        };
        crossing::enter::<Scenes>(world, place, inside, effects);
    }
    crossing::settle::<Scenes>(world);
}

/// The regions of the scenes, in [`Regions`]. A region's place is the number in its [`RegionId`]:
/// the runtime adds them from 0 and never removes one.
pub(crate) struct Scenes;

impl Rooms for Scenes {
    fn count(world: &World) -> u32 {
        let count = world.part::<Regions>(Regions::NAME).ids().count();
        u32::try_from(count).expect("fewer regions than a project may have")
    }
    fn inside(world: &World, place: u32) -> Vec<Entity> {
        let regions = world.part::<Regions>(Regions::NAME);
        regions.inside(id(&regions, place)).to_vec()
    }
    fn visit(world: &mut World, place: u32, inside: Vec<Entity>) -> (Vec<Entity>, u64) {
        let mut regions = world.part_mut::<Regions>(Regions::NAME);
        let id = id(&regions, place);
        let crossings = regions.visit(id, inside);
        let entered = crossings.entered.into_iter().map(|(_, e)| e).collect();
        (entered, crossings.left.len() as u64)
    }
}

fn id(regions: &Regions, place: u32) -> RegionId {
    let place = usize::try_from(place).expect("a place of a region");
    regions.ids().nth(place).expect("no region ever goes")
}
