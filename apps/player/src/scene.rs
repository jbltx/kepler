//! A pile that falls on a floor, to look at physics and to measure it. This is simulation, so all of
//! it lives in the world, and only a tick changes it.

use crate::show::{Seen, Show};
use kepler_ecs::{Component, Entity, Error, Resource, Schedule, World};
use kepler_math::{Pcg32, Quat, Vec3};
use kepler_physics::{Body, Motion, Physics, Shape};
use kepler_render::Thing;
use kepler_replay::Game;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, convert::Infallible};

/// More would fall for minutes, and Jolt has room for 16384.
pub const MOST_BODIES: u16 = 10_000;
/// The oldest ball goes when there are more.
const MOST_BALLS: usize = 100;
/// Half the side of the floor.
const FLOOR: f32 = 100.0;
/// What falls off the floor goes when it's this deep.
const DEPTH: f32 = -20.0;
/// Between two bodies of a new pile, and from the floor to the lowest ones.
const GAP: f32 = 2.0;
/// A body of a new pile is up to this far from its place in the grid.
const SHIFT: f32 = 0.2;
/// No body of the pile is larger, from its middle to its furthest point.
const REACH: f32 = 0.9;

const COLORS: [[u8; 3]; 6] = [
    [231, 111, 81],
    [244, 162, 97],
    [233, 196, 106],
    [42, 157, 143],
    [69, 123, 157],
    [214, 214, 206],
];

/// Somebody throws a ball.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Throw {
    pub from: Vec3,
    pub velocity: Vec3,
}

/// What the players did since the last tick.
#[derive(Default, Serialize, Deserialize)]
struct Inputs(Vec<Throw>);

impl Resource for Inputs {
    const NAME: &str = "player.inputs";
}

/// Oldest first.
#[derive(Default, Serialize, Deserialize)]
struct Balls(Vec<Entity>);

impl Resource for Balls {
    const NAME: &str = "player.balls";
}

/// How to draw an entity.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Look {
    shape: Shape,
    color: [u8; 3],
    squares: bool,
}

impl Component for Look {
    const NAME: &str = "player.look";
}

pub struct Scene {
    world: World,
    schedule: Schedule,
}

impl Scene {
    /// The same number of bodies always gives the same pile.
    pub fn new(bodies: u16) -> Self {
        let mut world = World::new();
        world.register::<Look>();
        world.add_part(Physics::NAME, Physics::default());
        world.set_resource(Inputs::default());
        world.set_resource(Balls::default());
        fill(&mut world, bodies);
        let mut schedule = Schedule::new();
        schedule
            .add("throw", throw)
            .add("physics", |world| {
                world
                    .part_mut::<Physics>(Physics::NAME)
                    .step(&BTreeMap::new());
            })
            .add("tidy", tidy);
        Self { world, schedule }
    }
}

impl Game for Scene {
    const NAME: &'static str = "pile";

    type Input = Throw;
    type Error = Infallible;

    fn input(&mut self, throw: &Throw) -> Result<(), Infallible> {
        self.world.resource_mut::<Inputs>().0.push(*throw);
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

/// Shows everything as it is.
pub struct Pile {
    pub bodies: u16,
}

impl Show for Pile {
    type Game = Scene;

    fn start(&mut self) -> Scene {
        Scene::new(self.bodies)
    }

    fn see(&mut self, scene: &Scene) -> Vec<Seen> {
        let physics = scene.world.part::<Physics>(Physics::NAME);
        let looks = scene.world.read::<Look>();
        let see = |(entity, look): (Entity, &Look)| {
            let thing = Thing {
                shape: shape(&look.shape),
                at: physics.transform(entity)?,
                color: look.color,
                squares: look.squares,
                material: kepler_render::Material::PLAIN,
                glow: 0.0,
            };
            Some(Seen::thing(entity, 0, thing))
        };
        looks.iter().filter_map(see).collect()
    }

    fn places(&self, scene: &Scene) -> BTreeMap<Entity, Vec3> {
        let physics = scene.world.part::<Physics>(Physics::NAME);
        let looks = scene.world.read::<Look>();
        let place =
            |(entity, _): (Entity, &Look)| Some((entity, physics.transform(entity)?.position));
        looks.iter().filter_map(place).collect()
    }

    fn status(&self, _: &Scene) -> String {
        "Pile".into()
    }
}

fn shape(shape: &Shape) -> kepler_render::Shape {
    match *shape {
        Shape::Box { half } => kepler_render::Shape::Box { half },
        Shape::Sphere { radius } => kepler_render::Shape::Sphere { radius },
        Shape::Capsule { half, radius } => kepler_render::Shape::Capsule { half, radius },
        Shape::Terrain(_) => unimplemented!("terrain can't be drawn yet"),
    }
}

fn throw(world: &mut World) {
    let throws = std::mem::take(&mut world.resource_mut::<Inputs>().0);
    for Throw { from, velocity } in throws {
        let look = Look {
            shape: Shape::Sphere { radius: 0.5 },
            color: [190, 40, 60],
            squares: true,
        };
        let body = Body {
            linear: velocity,
            ..Body::new(look.shape.clone(), Motion::Dynamic, from)
        };
        let ball = add(world, body, look);
        world.resource_mut::<Balls>().0.push(ball);
        if world.resource::<Balls>().0.len() > MOST_BALLS {
            let oldest = world.resource_mut::<Balls>().0.remove(0);
            world.despawn(oldest);
        }
    }
}

/// Removes what fell off the floor.
fn tidy(world: &mut World) {
    let physics = world.part::<Physics>(Physics::NAME);
    let deep = |e: &Entity| {
        physics
            .transform(*e)
            .is_some_and(|at| at.position.y < DEPTH)
    };
    let gone: Vec<_> = world
        .read::<Look>()
        .iter()
        .map(|(e, _)| e)
        .filter(deep)
        .collect();
    drop(physics);
    for entity in gone {
        world.resource_mut::<Balls>().0.retain(|b| *b != entity);
        world.despawn(entity);
    }
}

fn add(world: &mut World, body: Body, look: Look) -> Entity {
    let entity = world.spawn();
    world
        .part_mut::<Physics>(Physics::NAME)
        .add_body(entity, body);
    world.insert(entity, look);
    entity
}

/// How many bodies are next to each other in a new pile. It's about three times as high as wide.
fn side(bodies: u16) -> u16 {
    (1..)
        .find(|&side: &u16| 3 * u32::from(side).pow(3) >= bodies.into())
        .expect("28 is enough for all of u16")
}

/// Two opposite corners of a box around a new pile, and the floor below it.
pub fn bounds(bodies: u16) -> [Vec3; 2] {
    let side = side(bodies);
    let layers = bodies.div_ceil(side * side).max(1);
    let across = f32::from(side - 1) / 2.0 * GAP + SHIFT + REACH;
    let top = f32::from(layers) * GAP + REACH;
    [
        Vec3::new(-across, 0.0, -across),
        Vec3::new(across, top, across),
    ]
}

fn fill(world: &mut World, bodies: u16) {
    let half = Vec3::new(FLOOR, 0.5, FLOOR);
    let look = Look {
        shape: Shape::Box { half },
        color: [176, 180, 186],
        squares: true,
    };
    let floor = Body::new(look.shape.clone(), Motion::Static, Vec3::Y * -0.5);
    add(world, floor, look);

    let mut random = Pcg32::new(7, 0);
    let side = side(bodies);
    for i in 0..bodies {
        let mut between = |low: f32, high: f32| low + (high - low) * random.next_f32();
        // A loose grid, so that nothing starts inside of something else.
        let place = |n: u16| (f32::from(n % side) - f32::from(side - 1) / 2.0) * GAP;
        let position = Vec3::new(
            place(i) + between(-SHIFT, SHIFT),
            f32::from(i / side / side + 1) * GAP,
            place(i / side) + between(-SHIFT, SHIFT),
        );
        let shape = match i % 3 {
            0 => Shape::Box {
                half: Vec3::new(between(0.2, 0.5), between(0.2, 0.5), between(0.2, 0.5)),
            },
            1 => Shape::Sphere {
                radius: between(0.25, 0.5),
            },
            _ => Shape::Capsule {
                half: between(0.2, 0.45),
                radius: between(0.2, 0.35),
            },
        };
        let axis = Vec3::new(between(-1.0, 1.0), between(-1.0, 1.0), between(-1.0, 1.0));
        let mut body = Body::new(shape.clone(), Motion::Dynamic, position);
        body.at.rotation = Quat::from_axis_angle(axis, between(0.0, 3.0));
        body.angular = axis * 3.0;
        body.restitution = 0.25;
        let look = Look {
            squares: matches!(shape, Shape::Sphere { .. }),
            shape,
            color: COLORS[usize::from(i) % COLORS.len()],
        };
        add(world, body, look);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(scene: &Scene) -> usize {
        Pile { bodies: 0 }.see(scene).len()
    }

    fn tick(scene: &mut Scene, throws: &[Throw]) {
        for throw in throws {
            scene.input(throw).unwrap();
        }
        scene.tick().unwrap();
    }

    #[test]
    fn a_ball_that_leaves_the_floor_goes() {
        let mut scene = Scene::new(0);
        let throw = Throw {
            from: Vec3::X * (FLOOR + 1.0),
            velocity: Vec3::ZERO,
        };
        tick(&mut scene, &[throw]);
        assert_eq!(count(&scene), 2, "the floor and the ball");
        for _ in 0..180 {
            tick(&mut scene, &[]);
        }
        assert_eq!(count(&scene), 1);
        assert!(scene.world.resource::<Balls>().0.is_empty());
    }

    #[test]
    fn the_oldest_ball_goes_first() {
        let mut scene = Scene::new(0);
        let throw = |i: u16| Throw {
            from: Vec3::new(f32::from(i) * 1.5 - 75.0, 1.0, 0.0),
            velocity: Vec3::ZERO,
        };
        tick(&mut scene, &[throw(0)]);
        let oldest = scene.world.resource::<Balls>().0[0];
        for i in 1..=100 {
            tick(&mut scene, &[throw(i)]);
        }
        assert_eq!(count(&scene), 1 + MOST_BALLS);
        assert!(!scene.world.contains(oldest));
    }

    #[test]
    fn the_largest_pile_has_room() {
        assert_eq!(
            count(&Scene::new(MOST_BODIES)),
            usize::from(MOST_BODIES) + 1
        );
    }
}
