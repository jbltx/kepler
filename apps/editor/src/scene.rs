//! What the editor shows until a replay file holds something to draw: a pile that falls on a floor
//! while balls fly into it. This is simulation, so all of it lives in the world.

use crate::{
    scrubber::{Scrubber, Snapshots},
    show::{Section, Show},
};
use kepler_ecs::{Component, Entity, Error, Schedule, World};
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::{Body, Motion, Physics, Shape};
use kepler_render::Thing;
use kepler_replay::{Game, Header, Recorder};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, convert::Infallible};

pub const MOST_BODIES: u16 = 2000;
/// Bodies next to each other in a new pile.
const SIDE: u16 = 8;
/// Metres between two of them.
const GAP: f32 = 1.5;
/// Ticks between two balls, and how many a ball lives.
const BALL_EVERY: u64 = 45;
const BALL_TICKS: u32 = 240;

/// Somebody throws a ball.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Throw {
    pub from: Vec3,
    pub velocity: Vec3,
}

/// How to draw an entity.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Look {
    shape: Shape,
    color: [u8; 3],
    squares: bool,
}

impl Component for Look {
    const NAME: &str = "scene.look";
}

/// A thrown ball goes after a while.
#[derive(Serialize, Deserialize)]
struct Ball {
    ticks_left: u32,
}

impl Component for Ball {
    const NAME: &str = "scene.ball";
}

pub struct Pile {
    world: World,
    schedule: Schedule,
}

impl Pile {
    /// The same number of bodies always gives the same pile.
    pub fn new(bodies: u16) -> Self {
        let mut world = World::new();
        world.register::<Look>();
        world.register::<Ball>();
        world.add_part(Physics::NAME, Physics::default());
        let half = Vec3::new(60.0, 0.5, 60.0);
        let floor = Body::new(Shape::Box { half }, Motion::Static, Vec3::Y * -0.5);
        add(&mut world, floor, [176, 180, 186], true);
        for i in 0..bodies {
            add_to_pile(&mut world, i);
        }
        let mut schedule = Schedule::new();
        schedule
            .add("physics", |world| {
                let mut physics = world.part_mut::<Physics>(Physics::NAME);
                physics.step(&BTreeMap::new());
            })
            .add("balls", balls);
        Self { world, schedule }
    }
}

fn add(world: &mut World, body: Body, color: [u8; 3], squares: bool) -> Entity {
    let entity = world.spawn();
    let look = Look {
        shape: body.shape.clone(),
        color,
        squares,
    };
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    physics.add_body(entity, body);
    drop(physics);
    world.insert(entity, look);
    entity
}

fn add_to_pile(world: &mut World, i: u16) {
    // Turned and shifted a bit, each in another way, so that they don't stay a tower.
    let part = f32::from(i * 7 % 10) / 10.0;
    let place = |n: u16| (f32::from(n % SIDE) - f32::from(SIDE - 1) / 2.0) * GAP;
    let position = Vec3::new(
        place(i) + part * 0.2,
        f32::from(i / SIDE / SIDE + 1) * GAP,
        place(i / SIDE) - part * 0.2,
    );
    let size = 0.3 + part * 0.2;
    let (shape, color, squares) = match i % 3 {
        0 => {
            let half = Vec3::new(size, 0.3, 0.8 - size);
            (Shape::Box { half }, [231, 111, 81], false)
        }
        1 => (Shape::Sphere { radius: size }, [233, 196, 106], true),
        _ => {
            let (half, radius) = (size, 0.25);
            (Shape::Capsule { half, radius }, [42, 157, 143], false)
        }
    };
    let mut body = Body::new(shape, Motion::Dynamic, position);
    body.at.rotation = Quat::from_axis_angle(Vec3::new(1.0, part, 0.5), part * 3.0);
    add(world, body, color, squares);
}

fn balls(world: &mut World) {
    let mut gone = vec![];
    for (entity, ball) in world.write::<Ball>().iter_mut() {
        ball.ticks_left -= 1;
        if ball.ticks_left == 0 {
            gone.push(entity);
        }
    }
    for entity in gone {
        world.despawn(entity);
    }
}

impl Game for Pile {
    const NAME: &'static str = "pile";

    type Input = Throw;
    type Error = Infallible;

    fn input(&mut self, throw: &Throw) -> Result<(), Infallible> {
        let shape = Shape::Sphere { radius: 0.5 };
        let mut body = Body::new(shape, Motion::Dynamic, throw.from);
        body.linear = throw.velocity;
        let ball = add(&mut self.world, body, [190, 40, 60], true);
        let ticks_left = BALL_TICKS;
        self.world.insert(ball, Ball { ticks_left });
        Ok(())
    }

    fn tick(&mut self) -> Result<(), Error> {
        self.schedule.tick(&mut self.world)
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Show for Pile {
    fn things(&self) -> Vec<(Entity, Thing)> {
        let physics = self.world.part::<Physics>(Physics::NAME);
        let looks = self.world.read::<Look>();
        let thing = |(entity, look): (Entity, &Look)| {
            let thing = Thing {
                shape: shape(&look.shape),
                at: physics.transform(entity)?,
                color: look.color,
                squares: look.squares,
                material: kepler_render::Material::PLAIN,
                glow: 0.0,
            };
            Some((entity, thing))
        };
        let mut things: Vec<_> = looks.iter().filter_map(thing).collect();
        // Rows change their order when one goes, and a list that jumps is hard to read.
        things.sort_by_key(|(entity, _)| *entity);
        things
    }

    fn inspect(&self, entity: Entity) -> Vec<Section> {
        /// What the physics says about a body. It keeps its own storage, not a component.
        #[derive(Serialize)]
        struct Moving {
            at: Transform,
            velocity: Option<Vec3>,
            asleep: Option<bool>,
        }
        if !self.world.contains(entity) {
            return vec![];
        }
        let physics = self.world.part::<Physics>(Physics::NAME);
        let body = physics.transform(entity).map(|at| {
            let moving = Moving {
                at,
                velocity: physics.velocity(entity),
                asleep: physics.is_asleep(entity),
            };
            Section::new(Physics::NAME, &moving)
        });
        let look = Section::component::<Look>(&self.world, entity);
        let ball = Section::component::<Ball>(&self.world, entity);
        [body, look, ball].into_iter().flatten().collect()
    }

    fn pick(&self, from: Vec3, way: Vec3) -> Option<Entity> {
        let physics = self.world.part::<Physics>(Physics::NAME);
        // It refuses a way without a length, and there is nothing on that.
        let hits = physics.cast_ray(from, way).ok()?;
        Some(hits.first()?.entity)
    }
}

fn shape(shape: &Shape) -> kepler_render::Shape {
    match *shape {
        Shape::Box { half } => kepler_render::Shape::Box { half },
        Shape::Sphere { radius } => kepler_render::Shape::Sphere { radius },
        Shape::Capsule { half, radius } => kepler_render::Shape::Capsule { half, radius },
        Shape::Terrain(_) => unreachable!("this scene has no terrain"),
    }
}

/// Runs the scene for this many ticks, and gives the recorded run at tick 0. Its snapshots may take
/// up to `limit` bytes.
pub fn record(bodies: u16, ticks: u64, limit: usize) -> Result<Scrubber<Pile>, crate::Failure> {
    // Nobody compares these before there is a file.
    let header = Header {
        build: kepler_replay::build(),
        content: 0,
        scripts: 0,
        seed: 0,
    };
    let mut snapshots = Snapshots::new(limit);
    let mut recorder = Recorder::new(Pile::new(bodies), header, 0);
    loop {
        let tick = recorder.tick();
        if tick % BALL_EVERY == BALL_EVERY - 1 {
            // From another side each time.
            let turn = Quat::from_axis_angle(Vec3::Y, (tick / BALL_EVERY % 8) as f32 * 0.8);
            recorder.input(Throw {
                from: turn.rotate(Vec3::new(0.0, 5.0, 16.0)),
                velocity: turn.rotate(Vec3::new(0.0, 0.0, -25.0)),
            })?;
        }
        snapshots.offer(recorder.game().world())?;
        if tick == ticks {
            break;
        }
        recorder.advance(1)?;
    }
    let (replay, _) = recorder.finish()?;
    Ok(Scrubber::new(Pile::new(bodies), replay, snapshots)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ball_can_be_seen_and_inspected_until_it_goes() {
        let mut run = record(0, 400, usize::MAX).unwrap();
        let thrown = BALL_EVERY - 1;
        run.go_to(thrown).unwrap();
        let things = run.game().things();
        assert_eq!(things.len(), 2, "the floor and a ball");
        let ball = things[1].0;
        let sections = run.game().inspect(ball);
        let names: Vec<_> = sections.iter().map(|s| s.name).collect();
        assert_eq!(names, ["kepler.physics", "scene.look", "scene.ball"]);
        let value = |section: usize, path: &str| {
            let rows = &sections[section].rows;
            let row = rows.iter().find(|(p, _)| p == path);
            row.unwrap_or_else(|| panic!("no {path} in {rows:?}"))
                .1
                .clone()
        };
        assert_eq!(value(0, "at.position.y"), "5");
        assert_eq!(value(0, "velocity.z"), "-25");
        assert_eq!(value(0, "asleep"), "false");
        assert_eq!(value(1, "shape.Sphere.radius"), "0.5");
        assert_eq!(value(2, "ticks_left"), BALL_TICKS.to_string());

        run.go_to(thrown + u64::from(BALL_TICKS)).unwrap();
        assert!(run.game().inspect(ball).is_empty());
        assert!(run.game().things().iter().all(|(e, _)| *e != ball));
    }

    #[test]
    fn a_pick_gives_the_nearest_and_changes_nothing() {
        let mut run = record(1, 0, usize::MAX).unwrap();
        run.go_to(0).unwrap();
        let pile = run.game();
        let hash = pile.world().hash().unwrap();
        let [(floor, _), (body, thing)] = pile.things()[..] else {
            panic!("the floor and a body")
        };
        let above = thing.at.position + Vec3::Y * 10.0;
        assert_eq!(pile.pick(above, Vec3::Y * -100.0), Some(body));
        let beside = above + Vec3::X * 5.0;
        assert_eq!(pile.pick(beside, Vec3::Y * -100.0), Some(floor));
        assert_eq!(pile.pick(beside, Vec3::Y * 100.0), None);
        assert_eq!(pile.pick(beside, Vec3::ZERO), None);
        pile.inspect(body);
        assert_eq!(pile.world().hash().unwrap(), hash);
    }
}
