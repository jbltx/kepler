//! A world for the systems of `kepler-example-motion`, and the systems of `kepler-test-mischief`
//! that fail.

use std::{collections::BTreeMap, fmt::Write};

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_script::{Script, SystemHost, Table, Values};

/// The order of the project.
pub const ORDER: [&str; 2] = ["Move", "Countdown"];

struct Players {
    tick: u32,
    random: Pcg32,
}

impl SystemHost for Players {
    /// Two players. The first pushes in some ticks, the second never.
    fn actions(&self) -> Vec<BTreeMap<String, f64>> {
        let push = f64::from(self.tick % 7) * 0.25;
        let first = [("push".to_string(), push)].into_iter().collect();
        vec![first, BTreeMap::new()]
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.random
    }
}

/// With the five entities that it starts with.
fn world() -> (World, Vec<Entity>) {
    let mut world = World::new();
    let mut first = vec![];
    for name in ["motion.position", "motion.velocity", "countdown.timer"] {
        world.add_part(name, Table::default());
    }
    world.add_part("time.step", Values(vec![1.0 / 60.0]));
    for n in 0..5 {
        let entity = world.spawn();
        first.push(entity);
        let n = f64::from(n);
        world
            .part_mut::<Table>("motion.position")
            .insert(entity, vec![n, -n]);
        world
            .part_mut::<Table>("motion.velocity")
            .insert(entity, vec![1.0 - n * 0.5, n * 0.25]);
        world
            .part_mut::<Table>("countdown.timer")
            .insert(entity, vec![0.5 + n * 0.3]);
    }
    (world, first)
}

/// Runs the systems for `ticks` ticks, with a line for the state hash after each, then each
/// failing system once, with the hash before and after. After the first tick, a line gives the
/// position of the first entity, and after the last, how many of the first five are alive.
pub fn systems(motion: &mut Script, mischief: &mut Script, ticks: u32) -> String {
    let mut log = String::new();
    let (mut world, first) = world();
    let mut players = Players {
        tick: 0,
        random: Pcg32::new(9, 3),
    };
    for tick in 0..ticks {
        players.tick = tick;
        for name in ORDER {
            if let Err(failure) = motion.run_system(name, &mut world, &mut players) {
                writeln!(log, "tick {tick}: {failure}").unwrap();
            }
        }
        let hash = world.hash().unwrap();
        let count = world.entity_count();
        writeln!(log, "tick {tick}: {hash:016x}, {count} entities").unwrap();
        if tick == 0 {
            let at = world
                .part::<Table>("motion.position")
                .get(first[0])
                .map(<[f64]>::to_vec);
            writeln!(log, "first at: {at:?}").unwrap();
        }
    }
    let alive = first.iter().filter(|e| world.contains(**e)).count();
    writeln!(log, "first alive: {alive}").unwrap();
    let random = players.random.clone();
    for name in [
        "SystemPanics",
        "SystemNan",
        "SystemUndeclared",
        "SystemReadOnly",
    ] {
        let before = world.hash().unwrap();
        let result = mischief.run_system(name, &mut world, &mut players);
        let same = world.hash().unwrap() == before && players.random == random;
        let result = result.map_err(|f| f.to_string());
        writeln!(log, "{name}: {result:?}, unchanged: {same}").unwrap();
    }
    log
}
