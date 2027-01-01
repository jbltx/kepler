//! The example of #943 with real UGAS: `Warm` of the runtime's drift block applies `Warmth` to each
//! body near the origin whose `Speed` is under a threshold. `Twice`, the example of #975, applies it
//! twice and removes the first by its handle. A browser must give the state hashes of native code
//! and wasmtime.
//!
//! What a system asks of UGAS goes through the runtime's own code, so the browser runs what a game
//! runs. Only the space is simpler: physics needs Jolt, which this engine can't build for a browser.

use std::{fmt::Write, sync::Arc};

use kepler_ecs::{Component, Entity, Schedule, World};
use kepler_math::Pcg32;
use kepler_script::{Ask, Error, Play, Script, Space, SystemHost};
use kepler_ugas::content::{
    AttributeDef, AttributeSet, Content, ControllerDef, Definitions, Duration, EffectDef,
    Magnitude, Modifier, Operation,
};
use kepler_ugas::{AttributeId, ControllerId, view};
use serde::{Deserialize, Serialize};

#[path = "../../../../crates/sim/runtime/src/play.rs"]
pub(crate) mod play;

/// Where a body is.
#[derive(Serialize, Deserialize)]
pub(crate) struct Position(pub(crate) [f64; 3]);

impl Component for Position {
    const NAME: &str = "warm.position";
}

/// Each body: its controller and where it is. The first is slow and near, so `Warm` warms it once.
/// The second is as fast as the threshold, the third too far away.
const BODIES: [(&str, [f64; 3]); 3] = [
    ("Slow", [0.0, 0.0, 0.0]),
    ("Fast", [2.0, 0.0, 0.0]),
    ("Slow", [0.0, 40.0, 0.0]),
];

/// The world's stream for systems, and how the game answers what they ask of gameplay.
struct Host(Pcg32, Play);

impl SystemHost for Host {
    fn actions(&self) -> Vec<std::collections::BTreeMap<String, f64>> {
        vec![]
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.0
    }
    fn space(&self) -> Option<Space> {
        Some(space)
    }
    fn play(&self) -> Option<Play> {
        Some(self.1)
    }
}

/// Finds each body whose position is in a sphere, in the order of the entities, as the runtime's
/// space writes them.
fn space(world: &World, ask: Ask, _: Entity, _: Entity, n: &[f64]) -> Result<Vec<u8>, Error> {
    if ask != Ask::OverlapSphere {
        return Err(Error::Query(format!("{ask:?}")));
    }
    let positions = world.read::<Position>();
    let found = positions
        .iter()
        .filter(|(_, at)| near(at.0, [n[0], n[1], n[2]], n[3]));
    Ok(found.flat_map(|(e, _)| e.to_bits().to_le_bytes()).collect())
}

/// Whether `at` is in the sphere of `centre` and `radius`.
pub(crate) fn near(at: [f64; 3], centre: [f64; 3], radius: f64) -> bool {
    let squared: f64 = (0..3)
        .map(|i| (at[i] - centre[i]) * (at[i] - centre[i]))
        .sum();
    squared <= radius * radius
}

/// Runs UGAS, `before`, then `system`, for `ticks` ticks, with a line for the state hash after
/// each. Each line starts with the name of the system, and a system that fails says so on it.
pub(crate) fn run(
    drift: &mut Script,
    system: &str,
    world: &mut World,
    (play, before): (Play, fn(&mut World)),
    ticks: u32,
    log: &mut String,
) {
    let mut host = Host(Pcg32::new(9, 3), play);
    for tick in 0..ticks {
        kepler_ugas::tick(world);
        before(world);
        if let Err(failure) = drift.run_system(system, world, &mut host) {
            writeln!(log, "{system} tick {tick}: {failure}").unwrap();
        }
        Schedule::new().tick(world).unwrap();
        let hash = world.hash().unwrap();
        writeln!(log, "{system} tick {tick}: {hash:016x}").unwrap();
    }
}

fn controller(name: &str, speed: f64) -> ControllerDef {
    let attributes = vec![AttributeDef {
        name: "Speed".into(),
        base: speed,
        min: None,
        max: None,
    }];
    ControllerDef {
        name: name.into(),
        attribute_sets: vec![AttributeSet {
            name: "Set".into(),
            attributes,
        }],
        ..ControllerDef::default()
    }
}

/// The content of the drift project, with two speeds.
fn world() -> (World, Vec<Entity>) {
    let warmth = EffectDef {
        name: "Warmth".into(),
        duration: Duration::Infinite,
        modifiers: vec![Modifier {
            attribute: AttributeId::of("Speed"),
            operation: Operation::Add,
            magnitude: Magnitude::Value(1.0),
            channel: None,
        }],
        ..EffectDef::default()
    };
    let mut definitions = Definitions {
        effects: vec![warmth],
        controllers: vec![controller("Slow", 1.0), controller("Fast", 1.5)],
        ..Definitions::default()
    };
    play::add_tag_effects(&mut definitions);
    let mut world = World::new();
    kepler_ugas::install(&mut world, Arc::new(Content::new(definitions).unwrap()));
    world.register::<Position>();
    let mut random = Pcg32::new(5, 1);
    let mut bodies = vec![];
    for (name, at) in BODIES {
        let entity = world.spawn();
        let seed = u64::from(random.next_u32());
        kepler_ugas::add_controller(&mut world, entity, ControllerId::of(name), seed).unwrap();
        world.insert(entity, Position(at));
        bodies.push(entity);
    }
    (world, bodies)
}

/// Runs UGAS, then `Warm`, for `ticks` ticks, with a line for the state hash after each. At the
/// end, a line gives the `Speed` of each body. Then the same with `Twice`, in a new world. Each
/// line starts with the name of the system.
pub fn warm(drift: &mut Script, ticks: u32) -> String {
    let mut log = String::new();
    for system in ["Warm", "Twice"] {
        let (mut world, bodies) = world();
        let hooks = (play::answer as Play, (|_| {}) as fn(&mut World));
        run(drift, system, &mut world, hooks, ticks, &mut log);
        let speed =
            |body: &Entity| view(&world, *body).and_then(|v| v.current(AttributeId::of("Speed")));
        let speeds: Vec<_> = bodies.iter().map(speed).collect();
        let effects = |body: &Entity| view(&world, *body).map_or(0, |v| v.effects().count());
        let effects: Vec<_> = bodies.iter().map(effects).collect();
        writeln!(log, "{system} speeds: {speeds:?}, effects: {effects:?}").unwrap();
    }
    log
}
