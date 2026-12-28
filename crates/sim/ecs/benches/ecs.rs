//! Benchmarks for `cargo xtask benches`. It counts the instructions of each `bench_*` function
//! under callgrind: only that call, not the setup around it. `cargo bench` runs each once.

use std::hint::black_box;

use kepler_ecs::{Component, World};
use kepler_math::Vec3;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Position(Vec3);
#[derive(Serialize, Deserialize)]
struct Velocity(Vec3);
#[derive(Serialize, Deserialize)]
struct Health(f64);

impl Component for Position {
    const NAME: &str = "bench.position";
}
impl Component for Velocity {
    const NAME: &str = "bench.velocity";
}
impl Component for Health {
    const NAME: &str = "bench.health";
}

const ENTITIES: u16 = 10_000;

/// Every entity moves, every other one has health, as in a scene of a game.
fn world() -> World {
    let mut world = World::new();
    world.register::<Position>();
    world.register::<Velocity>();
    world.register::<Health>();
    for i in 0..ENTITIES {
        let e = world.spawn();
        let x = f32::from(i);
        world.insert(e, Position(Vec3::new(x, 0.0, 0.0)));
        world.insert(e, Velocity(Vec3::new(0.0, 1.0, x)));
        if i % 2 == 0 {
            world.insert(e, Health(f64::from(i)));
        }
    }
    world
}

/// One system: reads one column and writes another, joined by entity.
#[inline(never)]
fn bench_iterate(world: &World) {
    let velocities = world.read::<Velocity>();
    let mut positions = world.write::<Position>();
    for (e, position) in positions.iter_mut() {
        if let Some(velocity) = velocities.get(e) {
            position.0 += velocity.0 * 0.016;
        }
    }
}

#[inline(never)]
fn bench_snapshot(world: &World) -> Vec<u8> {
    world.save().expect("no NaN")
}

#[inline(never)]
fn bench_restore(world: &mut World, snapshot: &[u8]) {
    world.load(snapshot).expect("its own snapshot");
}

fn main() {
    let mut world = world();
    bench_iterate(black_box(&world));
    let snapshot = black_box(bench_snapshot(black_box(&world)));
    bench_restore(black_box(&mut world), black_box(&snapshot));
    black_box(world.hash().expect("no NaN"));
}
