//! The example of #976 with real UGAS and the runtime's own regions: `Shun` of the drift block takes
//! each warmed body near the origin out of the regions, and keeps it out. A browser must give the
//! state hashes of native code and wasmtime.
//!
//! Entering, leaving and keeping out go through the runtime's own code, so the browser runs what a
//! game runs. Only who is inside is simpler: the regions are spheres at fixed places, and the bodies
//! don't move, because physics needs Jolt, which this engine can't build for a browser.

use std::{fmt::Write, sync::Arc};

use kepler_ecs::{Entity, Resource, Schedule, World};
use kepler_math::Pcg32;
use kepler_script::{Ask, Error, Gameplay, Script, Space, SystemHost};
use kepler_ugas::content::{
    AttributeDef, AttributeSet, Content, ControllerDef, Definitions, Duration, EffectDef,
    Magnitude, Modifier, Operation,
};
use kepler_ugas::{Anchor, AttributeId, ControllerId, EffectId, view};
use serde::{Deserialize, Serialize};

use crate::warm::play;

#[path = "../../../../crates/sim/runtime/src/crossing.rs"]
mod crossing;

use crossing::{Applied, Rooms};

/// Each region: its centre and radius. Each warms who enters.
const REGIONS: [([f64; 3], f64); 2] = [([0.0, 0.0, 0.0], 5.0), ([0.0, 40.0, 0.0], 5.0)];

/// Where each body stays. The first is in a region near the origin, so `Shun` takes it out. The
/// second is in a region too far away for `Shun`, the third in none.
const BODIES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 40.0, 0.0], [0.0, 0.0, 20.0]];

/// Who is inside each region, the lowest entity first.
#[derive(Default, Serialize, Deserialize)]
struct Inside(Vec<Vec<Entity>>);

impl Resource for Inside {
    const NAME: &str = "shun.inside";
}

struct Fixed;

impl Rooms for Fixed {
    fn count(world: &World) -> u32 {
        let count = world.resource::<Inside>().0.len();
        u32::try_from(count).unwrap()
    }
    fn inside(world: &World, place: u32) -> Vec<Entity> {
        world.resource::<Inside>().0[place as usize].clone()
    }
    fn visit(world: &mut World, place: u32, mut inside: Vec<Entity>) -> (Vec<Entity>, u64) {
        inside.sort();
        inside.dedup();
        let mut all = world.resource_mut::<Inside>();
        let was = std::mem::replace(&mut all.0[place as usize], inside.clone());
        let entered = inside
            .iter()
            .filter(|e| !was.contains(e))
            .copied()
            .collect();
        let left = was.iter().filter(|e| !inside.contains(e)).count();
        (entered, left as u64)
    }
}

fn near(at: [f64; 3], centre: [f64; 3], radius: f64) -> bool {
    let squared: f64 = (0..3)
        .map(|i| (at[i] - centre[i]) * (at[i] - centre[i]))
        .sum();
    squared <= radius * radius
}

/// Finds who is inside each region, and applies or takes back `Warmth`, as the runtime's scenes
/// do.
fn regions(world: &mut World) {
    for (place, (centre, radius)) in (0..).zip(REGIONS) {
        let inside = {
            let anchors = world.read::<Anchor>();
            let applied = world.resource::<Applied>();
            anchors
                .iter()
                .filter(|(entity, _)| !applied.keeps_out(*entity))
                .filter(|(_, anchor)| near(anchor.position, centre, radius))
                .map(|(entity, _)| entity)
                .collect()
        };
        crossing::enter::<Fixed>(world, place, inside, &[EffectId::of("Warmth")]);
    }
    crossing::settle::<Fixed>(world);
}

struct Host(Pcg32);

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
    fn play(&self) -> Option<kepler_script::Play> {
        Some(gameplay)
    }
}

/// As the runtime's: the regions answer for themselves, UGAS for the rest.
fn gameplay(
    world: &mut World,
    what: Gameplay,
    entity: Entity,
    name: &str,
) -> Result<Vec<u8>, Error> {
    match what {
        Gameplay::LeaveRegions | Gameplay::KeepOut | Gameplay::LetIn => {
            crossing::answer::<Fixed>(world, what, entity)
        }
        _ => play::answer(world, what, entity, name),
    }
}

/// Finds each body whose anchor is in a sphere, in the order of the entities.
fn space(world: &World, ask: Ask, _: Entity, _: Entity, n: &[f64]) -> Result<Vec<u8>, Error> {
    if ask != Ask::OverlapSphere {
        return Err(Error::Query(format!("{ask:?}")));
    }
    let anchors = world.read::<Anchor>();
    let found = anchors
        .iter()
        .filter(|(_, at)| near(at.position, [n[0], n[1], n[2]], n[3]));
    Ok(found.flat_map(|(e, _)| e.to_bits().to_le_bytes()).collect())
}

/// The content of the drift project: `Warmth` adds 1 to a `Speed` of 1.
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
    let body = ControllerDef {
        name: "Body".into(),
        attribute_sets: vec![AttributeSet {
            name: "Set".into(),
            attributes: vec![AttributeDef {
                name: "Speed".into(),
                base: 1.0,
                min: None,
                max: None,
            }],
        }],
        ..ControllerDef::default()
    };
    let mut definitions = Definitions {
        effects: vec![warmth],
        controllers: vec![body],
        ..Definitions::default()
    };
    play::add_tag_effects(&mut definitions);
    let mut world = World::new();
    kepler_ugas::install(&mut world, Arc::new(Content::new(definitions).unwrap()));
    world.set_resource(Applied::default());
    world.set_resource(Inside(vec![vec![]; REGIONS.len()]));
    let mut random = Pcg32::new(7, 1);
    let mut bodies = vec![];
    for position in BODIES {
        let entity = world.spawn();
        let seed = u64::from(random.next_u32());
        kepler_ugas::add_controller(&mut world, entity, ControllerId::of("Body"), seed).unwrap();
        world.insert(entity, Anchor { position });
        bodies.push(entity);
    }
    (world, bodies)
}

/// Runs UGAS, the regions, then `Shun`, for `ticks` ticks, with a line for the state hash after
/// each. At the end, a line gives the `Speed` of each body. Then the regions update once more,
/// without `Shun`, and a line gives who is inside each: whom `Shun` keeps out doesn't enter.
pub fn shun(drift: &mut Script, ticks: u32) -> String {
    let mut log = String::new();
    let (mut world, bodies) = world();
    let mut host = Host(Pcg32::new(9, 3));
    for tick in 0..ticks {
        kepler_ugas::tick(&mut world);
        regions(&mut world);
        if let Err(failure) = drift.run_system("Shun", &mut world, &mut host) {
            writeln!(log, "tick {tick}: {failure}").unwrap();
        }
        Schedule::new().tick(&mut world).unwrap();
        let hash = world.hash().unwrap();
        writeln!(log, "tick {tick}: {hash:016x}").unwrap();
    }
    let speed =
        |body: &Entity| view(&world, *body).and_then(|v| v.current(AttributeId::of("Speed")));
    let speeds: Vec<_> = bodies.iter().map(speed).collect();
    writeln!(log, "speeds: {speeds:?}").unwrap();
    regions(&mut world);
    let inside = &world.resource::<Inside>().0;
    let index = |e: &Entity| bodies.iter().position(|b| b == e).unwrap();
    let inside: Vec<Vec<usize>> = inside
        .iter()
        .map(|r| r.iter().map(index).collect())
        .collect();
    writeln!(log, "inside: {inside:?}").unwrap();
    log
}
