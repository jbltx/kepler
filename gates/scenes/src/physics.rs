use kepler_ecs::{Entity, Resource, Schedule, World};
use kepler_math::{Pcg32, Vec3};
use kepler_physics::{Body, Heights, Joint, Motion, Physics, Shape};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const STACK: usize = 0;
const RAGDOLLS: usize = 1;

/// What the scene remembers between ticks.
#[derive(Serialize, Deserialize)]
struct Script {
    random: Pcg32,
    /// Groups of bodies, oldest first. A group goes as a whole.
    groups: Vec<Vec<Entity>>,
    towers: Vec<Vec<Entity>>,
    walkers: Vec<(Entity, [f32; 2])>,
}

impl Resource for Script {
    const NAME: &str = "scenes.script";
}

const DIRECTIONS: [[f32; 2]; 8] = [
    [4.0, 0.0],
    [2.8, 2.8],
    [0.0, 4.0],
    [-2.8, 2.8],
    [-4.0, 0.0],
    [-2.8, -2.8],
    [0.0, -4.0],
    [2.8, -2.8],
];

const SIDE: u32 = 64;

/// Smooth value noise in plain arithmetic.
#[allow(clippy::cast_precision_loss)] // Small integers.
fn heights() -> Heights {
    let lattice = |x: u32, z: u32| {
        let mut h = x.wrapping_mul(0x9e37_79b1) ^ z.wrapping_mul(0x85eb_ca77);
        h = (h ^ (h >> 15)).wrapping_mul(0x2c1b_3c6d);
        h = (h ^ (h >> 12)).wrapping_mul(0x297a_2d39);
        ((h ^ (h >> 15)) & 0xffff) as f32 / 65535.0
    };
    let noise = |x: u32, z: u32, cell: u32| {
        let smooth = |v: u32| {
            let t = (v % cell) as f32 / cell as f32;
            t * t * (3.0 - 2.0 * t)
        };
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let (ix, iz, t) = (x / cell, z / cell, smooth(x));
        mix(
            mix(lattice(ix, iz), lattice(ix + 1, iz), t),
            mix(lattice(ix, iz + 1), lattice(ix + 1, iz + 1), t),
            smooth(z),
        )
    };
    let samples = (0..SIDE * SIDE).map(|i| (i % SIDE, i / SIDE));
    let samples = samples.map(|(x, z)| 3.0 * noise(x, z, 9) + 0.4 * noise(x + 100, z + 100, 3));
    Heights::new(SIDE, 1.0, samples.collect()).expect("a valid grid")
}

pub fn empty(kind: usize) -> (World, Schedule) {
    let mut world = World::new();
    world.add_part(Physics::NAME, Physics::default());
    let random = Pcg32::new(42, u16::try_from(kind).expect("three scenes"));
    world.set_resource(Script {
        random,
        groups: vec![],
        towers: vec![],
        walkers: vec![],
    });
    let mut schedule = Schedule::new();
    schedule
        .add("script", [stack, ragdolls, characters][kind])
        .add("physics", |world| {
            let walk: BTreeMap<_, _> = world.resource::<Script>().walkers.iter().copied().collect();
            world.part_mut::<Physics>(Physics::NAME).step(&walk);
        });
    (world, schedule)
}

pub fn fill(world: &mut World) {
    let kind =
        usize::try_from(world.resource::<Script>().random.increment() / 2).expect("three scenes");
    let ground = if kind == STACK {
        Body::new(
            Shape::Box {
                half: Vec3::new(60.0, 1.0, 60.0),
            },
            Motion::Static,
            Vec3::Y * -1.0,
        )
    } else {
        Body::new(Shape::Terrain(heights()), Motion::Static, Vec3::ZERO)
    };
    add(world, ground);
    match kind {
        STACK => {
            for slot in 0..5 {
                let tower = tower(world, slot);
                world.resource_mut::<Script>().towers.push(tower);
            }
        }
        RAGDOLLS => (0..8).for_each(|_| ragdoll(world)),
        _ => {
            (0..24).for_each(|_| loose_box(world));
            (0..12).for_each(|_| walker(world));
        }
    }
}

fn add(world: &mut World, body: Body) -> Entity {
    let e = world.spawn();
    world.part_mut::<Physics>(Physics::NAME).add_body(e, body);
    e
}

/// In -1..1, on a grid of 1/64.
#[allow(clippy::cast_precision_loss)] // Small integers.
fn unit(world: &World) -> f32 {
    below(world, 129) as f32 / 64.0 - 1.0
}

fn below(world: &World, n: u32) -> i32 {
    world
        .resource_mut::<Script>()
        .random
        .next_int(0, n.into())
        .expect("n is above zero")
}

/// The last tick of every `n`.
fn every(world: &World, n: u64) -> bool {
    world.tick() % n == n - 1
}

fn drop_oldest_group(world: &mut World) {
    let group = world.resource_mut::<Script>().groups.remove(0);
    for e in group {
        world.despawn(e);
    }
}

fn keep(world: &World, group: Vec<Entity>) {
    world.resource_mut::<Script>().groups.push(group);
}

#[allow(clippy::cast_precision_loss)] // Small integers.
fn tower(world: &mut World, slot: usize) -> Vec<Entity> {
    let half = Vec3::new(0.5, 0.5, 0.5);
    (0..10u32)
        .map(|i| {
            let lean = if i % 2 == 0 { 0.03 } else { 0.0 };
            let at = Vec3::new(slot as f32 * 3.0 - 6.0 + lean, 0.5 + i as f32, 0.0);
            add(world, Body::new(Shape::Box { half }, Motion::Dynamic, at))
        })
        .collect()
}

#[allow(clippy::cast_precision_loss)] // Small integers.
fn stack(world: &mut World) {
    if every(world, 110) {
        if world.resource::<Script>().groups.len() == 10 {
            drop_oldest_group(world);
        }
        let x = below(world, 5) as f32 * 3.0 - 6.0 + 0.3 * unit(world);
        let at = Vec3::new(x, 2.0 + 2.0 * unit(world).abs(), 14.0);
        let linear = Vec3::new(unit(world), 3.0, -22.0);
        let ball = Body::new(Shape::Sphere { radius: 0.4 }, Motion::Dynamic, at);
        let e = add(world, Body { linear, ..ball });
        keep(world, vec![e]);
    }
    if every(world, 600) {
        let slot = usize::try_from(below(world, 5)).expect("not negative");
        let old = std::mem::take(&mut world.resource_mut::<Script>().towers[slot]);
        for e in old {
            world.despawn(e);
        }
        let new = tower(world, slot);
        world.resource_mut::<Script>().towers[slot] = new;
    }
}

fn ragdolls(world: &mut World) {
    if every(world, 170) {
        drop_oldest_group(world);
        ragdoll(world);
    }
}

/// Eleven parts and ten joints.
fn ragdoll(world: &mut World) {
    struct Limb {
        parent: usize,
        shape: Shape,
        center: Vec3,
        joint: Vec3,
        cone: f32,
        twist: [f32; 2],
    }
    let limb = |parent, shape, center: [f32; 3], joint: [f32; 3], cone, twist| Limb {
        parent,
        shape,
        center: Vec3::new(center[0], center[1], center[2]),
        joint: Vec3::new(joint[0], joint[1], joint[2]),
        cone,
        twist,
    };
    let block = |x, y, z| Shape::Box {
        half: Vec3::new(x, y, z),
    };
    let bone = |half, radius| Shape::Capsule { half, radius };

    let mut limbs = vec![
        limb(
            0,
            block(0.17, 0.10, 0.11),
            [0.0, 0.0, 0.0],
            [0.0; 3],
            0.0,
            [0.0; 2],
        ),
        limb(
            0,
            block(0.18, 0.22, 0.11),
            [0.0, 0.34, 0.0],
            [0.0, 0.11, 0.0],
            0.5,
            [-0.3, 0.5],
        ),
        limb(
            1,
            Shape::Sphere { radius: 0.12 },
            [0.0, 0.71, 0.0],
            [0.0, 0.57, 0.0],
            0.6,
            [-0.7, 0.4],
        ),
    ];
    for side in [-1.0f32, 1.0] {
        let (x, l) = (side * 0.26, side * 0.12);
        let arm = limbs.len();
        limbs.push(limb(
            1,
            bone(0.10, 0.06),
            [x, 0.36, 0.0],
            [x, 0.52, 0.0],
            1.2,
            [-0.5, 0.9],
        ));
        limbs.push(limb(
            arm,
            bone(0.10, 0.05),
            [x, 0.03, 0.0],
            [x, 0.19, 0.0],
            0.9,
            [-0.2, 0.6],
        ));
        let leg = limbs.len();
        limbs.push(limb(
            0,
            bone(0.13, 0.07),
            [l, -0.32, 0.0],
            [l, -0.11, 0.0],
            0.9,
            [-0.2, 0.4],
        ));
        limbs.push(limb(
            leg,
            bone(0.13, 0.06),
            [l, -0.73, 0.0],
            [l, -0.53, 0.0],
            0.8,
            [-0.1, 0.3],
        ));
    }

    let at = Vec3::new(12.0 * unit(world), 8.0, 12.0 * unit(world));
    let spin = Vec3::new(unit(world), unit(world), unit(world)) * 3.0;
    let push = Vec3::new(unit(world), 0.0, unit(world)) * 3.0;
    let parts: Vec<Entity> = limbs
        .iter()
        .map(|l| {
            let body = Body::new(l.shape.clone(), Motion::Dynamic, at + l.center);
            add(
                world,
                Body {
                    linear: push + spin.cross(l.center),
                    angular: spin,
                    ..body
                },
            )
        })
        .collect();
    let mut physics = world.part_mut::<Physics>(Physics::NAME);
    for (l, &part) in limbs.iter().zip(&parts).skip(1) {
        physics.add_joint(Joint {
            a: parts[l.parent],
            b: part,
            anchor_a: l.joint - limbs[l.parent].center,
            anchor_b: l.joint - l.center,
            cone: l.cone,
            twist: l.twist,
        });
    }
    drop(physics);
    keep(world, parts);
}

fn loose_box(world: &mut World) {
    let at = Vec3::new(18.0 * unit(world), 7.0, 18.0 * unit(world));
    let half = Vec3::new(0.3 + 0.1 * unit(world), 0.3, 0.4);
    let e = add(world, Body::new(Shape::Box { half }, Motion::Dynamic, at));
    keep(world, vec![e]);
}

fn direction(world: &World) -> [f32; 2] {
    DIRECTIONS[usize::try_from(below(world, 8)).expect("not negative")]
}

fn walker(world: &mut World) {
    let at = Vec3::new(16.0 * unit(world), 6.0, 16.0 * unit(world));
    let e = world.spawn();
    world
        .part_mut::<Physics>(Physics::NAME)
        .add_character(e, at);
    let walk = direction(world);
    world.resource_mut::<Script>().walkers.push((e, walk));
}

fn characters(world: &mut World) {
    if every(world, 130) {
        drop_oldest_group(world);
        loose_box(world);
    }
    if every(world, 700) {
        let (e, _) = world.resource_mut::<Script>().walkers.remove(0);
        world.despawn(e);
        walker(world);
    }
    let walkers = world.resource::<Script>().walkers.clone();
    for (i, (e, mut walk)) in walkers.into_iter().enumerate() {
        if (world.tick() + 7 * i as u64).is_multiple_of(90) {
            walk = if below(world, 4) == 0 {
                [0.0; 2]
            } else {
                direction(world)
            };
        }
        // Turn back before the edge of the terrain.
        let at = world
            .part::<Physics>(Physics::NAME)
            .transform(e)
            .expect("a walker")
            .position;
        for (position, speed) in [at.x, at.z].into_iter().zip(&mut walk) {
            if position.abs() > 24.0 {
                *speed = if position > 0.0 { -4.0 } else { 4.0 };
            }
        }
        world.resource_mut::<Script>().walkers[i].1 = walk;
    }
}
