//! A scene that asks a lot, for comparing platforms. `tests/queries.rs` runs it natively. As wasm:
//!
//! ```bash
//! cargo build -p kepler-physics --example query_digest --target wasm32-unknown-unknown
//! node -e 'WebAssembly.instantiate(fs.readFileSync(process.argv[1])).then(({ instance }) =>
//!     console.log(BigInt.asUintN(64, instance.exports.digest()).toString(16)))' \
//!     target/wasm32-unknown-unknown/debug/examples/query_digest.wasm
//! ```

use kepler_ecs::{Entity, World};
use kepler_math::{Pcg32, Quat, Transform, Vec3};
use kepler_physics::{Body, Heights, Hit, Motion, Physics, Shape};
use std::cell::RefMut;
use std::collections::BTreeMap;

pub const TICKS: u16 = 120;

/// Bodies of each shape fall on terrain between walls, two characters walk through them, and bodies
/// come and go.
pub struct Scene {
    pub world: World,
    walker: Entity,
    foe: Entity,
}

impl Scene {
    pub fn start() -> Self {
        let mut world = World::new();
        world.add_part(Physics::NAME, Physics::default());
        let (walker, foe) = (world.spawn(), world.spawn());
        let mut scene = Self { world, walker, foe };
        let heights = (0..256u16).map(|i| f32::from(i * 7 % 11) * 0.06).collect();
        let ground = Shape::Terrain(Heights::new(16, 1.5, heights).unwrap());
        scene.add(Body::new(ground, Motion::Static, Vec3::ZERO));
        for side in [-9.0, 9.0] {
            let half = Vec3::new(0.5, 4.0, 9.0);
            scene.add(Body::new(
                Shape::Box { half },
                Motion::Static,
                Vec3::X * side,
            ));
        }
        for i in 0..40u16 {
            let (x, z) = (f32::from(i % 7) * 2.0 - 6.0, f32::from(i % 5) * 2.5 - 5.0);
            scene.drop_one(i, Vec3::new(x, 2.0 + f32::from(i) * 0.2, z));
        }
        scene
            .physics()
            .add_character(walker, Vec3::new(-3.0, 3.0, 0.0));
        scene.physics().add_character(foe, Vec3::new(3.0, 3.0, 1.0));
        scene
    }

    /// Without anything in it, to load into.
    pub fn empty() -> World {
        let mut world = World::new();
        world.add_part(Physics::NAME, Physics::default());
        world
    }

    pub fn physics(&self) -> RefMut<'_, Physics> {
        self.world.part_mut(Physics::NAME)
    }

    fn add(&mut self, body: Body) -> Entity {
        let e = self.world.spawn();
        self.physics().add_body(e, body);
        e
    }

    fn drop_one(&mut self, i: u16, at: Vec3) {
        let size = 0.2 + f32::from(i % 4) * 0.15;
        let shape = match i % 3 {
            0 => Shape::Sphere { radius: size },
            1 => Shape::Box {
                half: Vec3::new(size, 0.3, 0.4),
            },
            _ => Shape::Capsule {
                half: size,
                radius: 0.25,
            },
        };
        let mut body = Body::new(shape, Motion::Dynamic, at);
        body.at.rotation = Quat::from_axis_angle(Vec3::new(1.0, 0.5, -0.3), f32::from(i));
        body.linear = Vec3::new(f32::from(i % 5) - 2.0, 0.0, f32::from(i % 3) - 1.0) * 3.0;
        self.add(body);
    }

    /// Steps, and then sometimes adds or removes a body, which Jolt's tree sees before the next step.
    pub fn tick(&mut self, tick: u16) {
        let walk = BTreeMap::from([(self.walker, [2.0, 0.5]), (self.foe, [-2.0, 0.0])]);
        self.physics().step(&walk);
        if tick.is_multiple_of(3) {
            let x = f32::from(tick % 13) - 6.0;
            self.drop_one(tick, Vec3::new(x, 3.0, 0.0));
        }
        if tick.is_multiple_of(4) {
            // The third entity is the ground.
            let bodies = kepler_ecs::Part::entities(&*self.physics());
            let gone = bodies[usize::from(5 + tick % 30)];
            if gone != self.walker && gone != self.foe {
                self.world.despawn(gone);
            }
        }
    }

    /// The bits of everything that a fixed set of queries finds.
    pub fn ask(&self, seed: u64) -> Vec<u64> {
        let mut out = Vec::new();
        let mut random = Pcg32::new(seed, 0);
        let mut pick = |size: f32| {
            let mut one = || {
                let steps = random.next_int(-1000, 1001).unwrap();
                f32::from(i16::try_from(steps).unwrap()) / 1000.0 * size
            };
            Vec3::new(one(), one(), one())
        };
        let physics = self.physics();
        for i in 0..24u8 {
            // Low, where the bodies are.
            let place = pick(8.0);
            let from = Transform {
                position: Vec3::new(place.x, place.y.abs() * 0.3, place.z),
                rotation: Quat::from_axis_angle(pick(1.0), f32::from(i)),
            };
            let way = pick(12.0);
            let motion = Vec3::new(way.x, way.y * 0.1 - 0.5, way.z);
            let size = 0.1 + f32::from(i) * 0.05;
            let shape = match i % 3 {
                0 => Shape::Sphere { radius: size },
                1 => Shape::Box {
                    half: Vec3::new(size, 0.5, 0.3),
                },
                _ => Shape::Capsule {
                    half: 0.5,
                    radius: size,
                },
            };
            note(&mut out, &physics.cast_ray(from.position, motion).unwrap());
            note(&mut out, &physics.cast_shape(&shape, from, motion).unwrap());
            let inside = physics.overlap(&shape, from).unwrap();
            out.push(inside.len() as u64);
            out.extend(inside.iter().map(|e| e.to_bits()));
        }
        out
    }
}

fn note(out: &mut Vec<u64>, hits: &[Hit]) {
    out.push(hits.len() as u64);
    for h in hits {
        out.push(h.entity.to_bits());
        let (p, n) = (h.point, h.normal);
        let numbers = [h.distance, p.x, p.y, p.z, n.x, n.y, n.z];
        out.extend(numbers.map(|v| u64::from(v.to_bits())));
    }
}

/// One number for all answers in all ticks (FNV-1a).
#[unsafe(no_mangle)]
pub extern "C" fn digest() -> u64 {
    let mut scene = Scene::start();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for tick in 0..TICKS {
        scene.tick(tick);
        for word in scene.ask(u64::from(tick)) {
            for byte in word.to_le_bytes() {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
    }
    hash
}
