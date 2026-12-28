//! Benchmarks for `cargo xtask benches`. It counts the instructions of each `bench_*` function
//! under callgrind: only that call, not the setup around it. `cargo bench` runs each once.

use std::{collections::BTreeMap, hint::black_box};

use kepler_ecs::World;
use kepler_math::Vec3;
use kepler_physics::{Body, Motion, Physics, Shape};

const TOWERS: u8 = 4;
const BOXES: u8 = 10;
const TICKS: u32 = 30;

/// A floor and towers of boxes, which fall onto each other and settle.
fn stack() -> (World, Physics) {
    let mut world = World::new();
    let mut physics = Physics::default();
    let mut add = |body| physics.add_body(world.spawn(), body);
    let floor = Shape::Box {
        half: Vec3::new(20.0, 1.0, 20.0),
    };
    add(Body::new(floor, Motion::Static, Vec3::Y * -1.0));
    let half = Vec3::new(0.5, 0.5, 0.5);
    for tower in 0..TOWERS {
        for level in 0..BOXES {
            // A small gap, so that they fall and collide.
            let at = Vec3::new(f32::from(tower) * 3.0, 0.55 + f32::from(level) * 1.05, 0.0);
            add(Body::new(Shape::Box { half }, Motion::Dynamic, at));
        }
    }
    (world, physics)
}

/// The first ticks of the stack, while the boxes touch and push each other.
#[inline(never)]
fn bench_box_stack(physics: &mut Physics) {
    let walk = BTreeMap::new();
    for _ in 0..TICKS {
        physics.step(&walk);
    }
}

fn main() {
    let (world, mut physics) = stack();
    bench_box_stack(black_box(&mut physics));
    black_box(world);
}
