//! Regions of the world, such as an acid block, and who enters, stays and leaves. And who is near, in
//! a cone or in sight: [`overlap_sphere`], [`overlap_cone`] and [`line_of_sight`] (UGAS §17.2).
//!
//! [`Regions`] is a [`Part`] of the world. It has to be: who was inside decides who enters next, and
//! the positions after a restore can't tell. It is a crate of its own because it has its own state
//! and needs only what [`Physics`] offers to everybody.
//!
//! ```
//! use kepler_ecs::World;
//! use kepler_math::{Transform, Vec3};
//! use kepler_physics::{Body, Motion, Physics, Shape};
//! use kepler_spatial::{Region, Regions};
//!
//! let mut world = World::new();
//! world.add_part(Physics::NAME, Physics::default());
//! world.add_part(Regions::NAME, Regions::default());
//! let ball = world.spawn();
//!
//! let mut physics = world.part_mut::<Physics>(Physics::NAME);
//! let mut regions = world.part_mut::<Regions>(Regions::NAME);
//! physics.add_body(ball, Body::new(Shape::Sphere { radius: 0.5 }, Motion::Dynamic, Vec3::ZERO));
//! let half = Vec3::new(2.0, 1.0, 2.0);
//! let acid = regions.add(Region { shape: Shape::Box { half }, at: Transform::default() })?;
//!
//! assert_eq!(regions.update(&physics)?.entered, [(acid, ball)]);
//! assert_eq!(regions.update(&physics)?.stayed, [(acid, ball)]);
//! # Ok::<(), kepler_physics::QueryError>(())
//! ```
//!
//! # Who is inside
//!
//! [`Regions::update`] takes everything that [`Physics::overlap`] finds: each body or character that
//! touches the region, also static ones such as the ground. For another rule, find out yourself and
//! call [`Regions::visit`].
//!
//! # What a fast body can do
//!
//! Regions look at where things are during an update, not at the way between two updates. What is on
//! one side in one update and on the other side in the next one was never inside, and nobody says so.
//!
//! A body moving straight is seen if its way in one tick is no longer than the region and the body
//! together, both measured along that way. At 60 ticks a second, a ball 1 m across needs less than
//! 72 m/s to be seen by a region of 20 cm. At 500 m/s, where Jolt stops bodies, it needs a region of
//! 7.4 m. The edges of a box are rounded by up to 2 cm, so across an edge or a corner it is less.
//! Whoever updates only every few ticks has to count the way between two updates.
//!
//! If a thin region must not miss anything, make it thicker, or ask [`Physics::cast_shape`] about the
//! way of what is fast.

mod query;

pub use query::{SpatialFilter, line_of_sight, overlap_cone, overlap_sphere};

use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Entity, Part};
use kepler_math::f32::clamp;
use kepler_math::{Transform, Vec3};
use kepler_physics::{Physics, QueryError, Shape};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Where a region is. It isn't a body: nothing bumps into it, and it doesn't move.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Region {
    /// Not terrain.
    pub shape: Shape,
    pub at: Transform,
}

impl Region {
    /// Whether a point is inside or on the surface. [`Regions::visit`] can use it for entities of
    /// which only the position counts. Terrain has no inside.
    #[must_use]
    pub fn contains(&self, point: Vec3) -> bool {
        let p = self.at.inverse().apply(point);
        let is_near = |center: Vec3, radius: f32| (p - center).length_squared() <= radius * radius;
        match self.shape {
            Shape::Sphere { radius } => is_near(Vec3::ZERO, radius),
            Shape::Box { half } => {
                p.x.abs() <= half.x && p.y.abs() <= half.y && p.z.abs() <= half.z
            }
            Shape::Capsule { half, radius } => is_near(Vec3::Y * clamp(p.y, -half, half), radius),
            Shape::Terrain(_) => false,
        }
    }
}

/// Regions compare in the order in which they were added. An id is never used again.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RegionId(u32);

/// What an update found. Each list goes region by region, in the order in which they were added, and
/// within a region from the lowest entity to the highest. That isn't the order in which entities were
/// spawned, because a new one can take the index of an old one.
///
/// Who steps from one region into another in one update is in `entered` and in `left`. UGAS wants all
/// entries handled before any exit, so that a tag that both regions grant is never gone in between.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[must_use = "nothing reports these again"]
pub struct Crossings {
    /// Inside now, and not in the last update.
    pub entered: Vec<(RegionId, Entity)>,
    /// Inside now and in the last update.
    pub stayed: Vec<(RegionId, Entity)>,
    /// Inside in the last update, and not now.
    pub left: Vec<(RegionId, Entity)>,
}

/// All regions, and who was inside in the last update.
///
/// **A despawned entity** is inside nothing from then on, and nothing reports that it left: there is
/// nobody left to tell it about. An entity that only loses its body leaves in the next update.
///
/// **A removed region** gives those who were inside to the caller of [`remove`](Self::remove), and no
/// update mentions it again.
#[derive(Default)]
pub struct Regions {
    next: u32,
    all: BTreeMap<RegionId, (Region, Members)>,
}

/// The lowest entity first, each once.
type Members = Vec<Entity>;

impl Regions {
    /// The name to add it to a world with.
    pub const NAME: &str = "kepler.regions";

    /// Nobody is inside until the next update.
    ///
    /// # Errors
    /// Those of [`Physics::overlap`]. Nothing was added then.
    ///
    /// # Panics
    /// After 2^32 - 1 regions.
    pub fn add(&mut self, region: Region) -> Result<RegionId, QueryError> {
        region.shape.check_query(region.at)?;
        let id = RegionId(self.next);
        self.next = id.0.checked_add(1).expect("fewer than 2^32 regions");
        self.all.insert(id, (region, vec![]));
        Ok(id)
    }

    /// Who was inside, the lowest entity first. They have left now, and no update will say so.
    /// `None` if the region is gone already.
    pub fn remove(&mut self, id: RegionId) -> Option<Vec<Entity>> {
        self.all.remove(&id).map(|(_, members)| members)
    }

    /// In the order in which they were added.
    pub fn ids(&self) -> impl Iterator<Item = RegionId> {
        self.all.keys().copied()
    }

    #[must_use]
    pub fn get(&self, id: RegionId) -> Option<&Region> {
        self.all.get(&id).map(|(region, _)| region)
    }

    /// Who was inside in the last update, the lowest entity first. Nobody if the region is gone.
    #[must_use]
    pub fn inside(&self, id: RegionId) -> &[Entity] {
        self.all.get(&id).map_or(&[], |(_, members)| members)
    }

    /// Finds out who is inside each region, where things are now. Call it after the physics
    /// stepped: a second call before the next step finds that everybody stayed.
    ///
    /// # Errors
    /// Those of [`Physics::overlap`]. Nothing changed then.
    pub fn update(&mut self, physics: &Physics) -> Result<Crossings, QueryError> {
        let ask = |(region, _): &(Region, Members)| physics.overlap(&region.shape, region.at);
        let found: Vec<Members> = self.all.values().map(ask).collect::<Result<_, _>>()?;
        let mut out = Crossings::default();
        for ((&id, (_, members)), now) in self.all.iter_mut().zip(found) {
            replace(id, members, now, &mut out);
        }
        Ok(out)
    }

    /// Like [`update`](Self::update) for one region, with your own answer to who is inside. The order
    /// of `inside` doesn't matter. They must be alive, or the world can't be saved.
    ///
    /// UGAS needs this. There, the position of an entity counts and not its size. A region can also
    /// ask for a tag, which another region may have granted a moment ago. So visit the regions in
    /// order, handle `entered` at once, and handle everybody in `left` after the last region.
    ///
    /// # Panics
    /// If the region is gone.
    pub fn visit(&mut self, id: RegionId, mut inside: Vec<Entity>) -> Crossings {
        inside.sort();
        inside.dedup();
        let (_, members) = self.all.get_mut(&id).expect("the region is gone");
        let mut out = Crossings::default();
        replace(id, members, inside, &mut out);
        out
    }

    fn read(input: &mut Reader<'_>) -> Result<Self, CodecError> {
        let (next, all) = input.value()?;
        let regions = Self { next, all };
        for (id, (region, members)) in &regions.all {
            let fault = if id.0 >= next {
                Some("an id that no region has yet")
            } else if !members.is_sorted_by(|a, b| a < b) {
                Some("the entities inside a region are out of order")
            } else {
                None
            };
            if let Some(fault) = fault {
                return Err(CodecError::Invalid(fault.into()));
            }
            region
                .shape
                .check_query(region.at)
                .map_err(|e| CodecError::Invalid(e.to_string()))?;
        }
        Ok(regions)
    }
}

/// Both lists of entities are in order.
fn replace(id: RegionId, members: &mut Members, now: Members, out: &mut Crossings) {
    for &e in &now {
        let list = match members.binary_search(&e) {
            Ok(_) => &mut out.stayed,
            Err(_) => &mut out.entered,
        };
        list.push((id, e));
    }
    let gone = members.iter().filter(|e| now.binary_search(e).is_err());
    out.left.extend(gone.map(|&e| (id, e)));
    *members = now;
}

impl Part for Regions {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&(self.next, &self.all))
    }

    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        *self = Self::read(input)?;
        Ok(())
    }

    fn load_apart(&self, input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        Ok(Some(Box::new(Self::read(input)?)))
    }

    /// `add` lets no NaN in, and nothing else has numbers.
    fn take_touched(&mut self) -> bool {
        false
    }

    fn despawn(&mut self, entity: Entity) {
        for (_, members) in self.all.values_mut() {
            if let Ok(at) = members.binary_search(&entity) {
                members.remove(at);
            }
        }
    }

    fn entities(&self) -> Vec<Entity> {
        self.all.values().flat_map(|(_, m)| m).copied().collect()
    }
}
