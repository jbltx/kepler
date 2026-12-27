//! The scenes that `kepler-physics` and `kepler-spatial` have for their queries and regions: bodies
//! of each shape fall on terrain, come and go, and two characters walk through them.

use kepler_ecs::{Entity, Error, Schedule, World};

use crate::{
    Play, mix,
    region_digest::{TICKS, Zones, query_digest::Scene},
};

fn next_tick(world: &mut World) -> Result<(), Error> {
    // Those scenes have no systems, but a snapshot has to know its tick.
    Schedule::new().tick(world)
}

fn tick_of(world: &World) -> u16 {
    u16::try_from(world.tick()).expect("the scenes are short")
}

/// Asks for rays, shapes on their way and overlaps in each tick.
pub struct Queries(Scene);

impl Queries {
    pub fn new(full: bool) -> Self {
        let mut scene = Scene::start();
        if !full {
            scene.world = Scene::empty();
        }
        Self(scene)
    }
}

impl Play for Queries {
    fn ticks(&self) -> u64 {
        TICKS.into()
    }

    fn world(&self) -> &World {
        &self.0.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.0.world
    }

    fn tick(&mut self) -> Result<u64, Error> {
        let tick = tick_of(&self.0.world);
        self.0.tick(tick);
        next_tick(&mut self.0.world)?;
        Ok(mix(self.0.world.hash()?, &self.0.ask(tick.into())))
    }
}

/// With regions that overlap, turn, and come and go too.
pub struct Regions(Zones);

impl Regions {
    pub fn new(full: bool) -> Self {
        let mut zones = Zones::start();
        if !full {
            *zones.world() = Zones::empty();
        }
        Self(zones)
    }
}

impl Play for Regions {
    fn ticks(&self) -> u64 {
        TICKS.into()
    }

    fn world(&self) -> &World {
        &self.0.0.world
    }

    fn world_mut(&mut self) -> &mut World {
        self.0.world()
    }

    fn tick(&mut self) -> Result<u64, Error> {
        let tick = tick_of(self.world());
        let (removed, found) = self.0.tick(tick);
        let removed = removed.map_or(vec![], |(_, inside)| inside);
        let pairs = [found.entered, found.stayed, found.left];
        let pairs = pairs.into_iter().flatten().map(|(_, entity)| entity);
        let reported: Vec<u64> = removed
            .into_iter()
            .chain(pairs)
            .map(Entity::to_bits)
            .collect();
        next_tick(self.0.world())?;
        Ok(mix(self.0.world().hash()?, &reported))
    }
}
