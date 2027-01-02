//! A world for the systems of `kepler-example-motion`, and the systems of `kepler-test-mischief`
//! that fail.

use std::{collections::BTreeMap, fmt::Write};

use kepler_ecs::{Entity, World};
use kepler_math::Pcg32;
use kepler_script::{Ask, Error, Gameplay, Play, Script, Space, SystemHost, Table, Values};

/// The order of the project.
pub const ORDER: [&str; 2] = ["Move", "Countdown"];

/// Where `SystemAsks` of `kepler-test-mischief` writes each answer that it gets, in order.
const ANSWERS: &str = "asked.answers";
/// Where the space writes what `SystemAsks` sets: the entity, then the numbers, for each call.
const SETS: &str = "asked.sets";

/// Where `SystemPlays` of `kepler-test-mischief` writes each answer that it gets, in order.
const PLAYED: &str = "played.answers";

struct Players {
    tick: u32,
    random: Pcg32,
    /// Who controls what: nothing until `SystemPlays`.
    controlled: BTreeMap<Entity, u32>,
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
    fn controlled(&self) -> BTreeMap<Entity, u32> {
        self.controlled.clone()
    }
    fn space(&self) -> Option<Space> {
        Some(space)
    }
    fn play(&self) -> Option<Play> {
        Some(play)
    }
}

/// UGAS without content, whose answers come from the entity and the name alone, so that a test can
/// tell each one apart. A name that starts with `No` is unknown.
fn play(_: &mut World, what: Gameplay, entity: Entity, name: &str) -> Result<Vec<u8>, Error> {
    if name.starts_with("No") {
        return Err(Error::NoEffect(name.into()));
    }
    let length = name.len() as u64;
    let bits = entity.to_bits();
    Ok(match what {
        Gameplay::Attribute => ((length + bits) as f64).to_le_bytes().to_vec(),
        Gameplay::BaseAttribute => (-(length as f64)).to_le_bytes().to_vec(),
        Gameplay::Tag => (length * 2).to_le_bytes().to_vec(),
        Gameplay::Remove => 3_u64.to_le_bytes().to_vec(),
        Gameplay::Apply => {
            let handle = if length.is_multiple_of(2) {
                length + bits
            } else {
                0
            };
            handle.to_le_bytes().to_vec()
        }
        Gameplay::Grant => vec![u8::from(length.is_multiple_of(2))],
        // Only the handle that `Burn` on entity 5 gets.
        Gameplay::RemoveHandle if name == "9" => vec![],
        Gameplay::RemoveHandle => return Err(Error::NoHandle(name.into(), entity.to_string())),
        Gameplay::Revoke => vec![u8::from(bits == 5)],
        Gameplay::LeaveRegions => (bits + 1).to_le_bytes().to_vec(),
        Gameplay::KeepOut => vec![u8::from(bits == 5)],
        Gameplay::LetIn => vec![u8::from(bits == 6)],
        // Only entity 5 striking entity 6 starts.
        Gameplay::Activate => vec![u8::from(bits == 5 && name == "6 Strike")],
        Gameplay::HasAttribute => vec![u8::from(length.is_multiple_of(2))],
    })
}

/// A space without physics, whose answers come from the question alone, so that a test can tell
/// each one apart. An overlap finds the entity whose bits are the count of its numbers. A setter
/// writes down what it got.
#[expect(clippy::unnecessary_wraps, reason = "a `Space` can fail")]
fn space(
    world: &World,
    ask: Ask,
    entity: Entity,
    other: Entity,
    n: &[f64],
) -> Result<Vec<u8>, Error> {
    let numbers = |values: &[f64]| values.iter().flat_map(|v| v.to_le_bytes()).collect();
    let bits = f64::from(u32::try_from(entity.to_bits()).unwrap_or(u32::MAX));
    Ok(match ask {
        Ask::Transform => numbers(&[bits, 2.0, 3.0, 0.0, 0.0, 0.0, 1.0]),
        Ask::Velocity => numbers(&[-bits, 0.5, 0.0]),
        Ask::OverlapSphere | Ask::OverlapBox | Ask::OverlapCone => {
            (n.len() as u64).to_le_bytes().to_vec()
        }
        Ask::Ray => {
            let mut hit = 7_u64.to_le_bytes().to_vec();
            hit.extend(numbers(&[n[2], n[0], n[1], n[2], 0.0, 0.0, 1.0]));
            hit
        }
        Ask::Sight => vec![u8::from(entity.to_bits() < other.to_bits())],
        Ask::SetTransform | Ask::SetVelocity | Ask::SetAngularVelocity => {
            let mut sets = world.part_mut::<Values>(SETS);
            sets.0.push(bits);
            sets.0.extend(n);
            vec![]
        }
    })
}

/// Each of these players pushes with 1.
struct Pushing(usize, Pcg32);

impl SystemHost for Pushing {
    fn actions(&self) -> Vec<BTreeMap<String, f64>> {
        let push = [("push".to_string(), 1.0)].into_iter().collect();
        vec![push; self.0]
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.1
    }
}

/// How far `Move` of `kepler-example-motion` takes an entity at rest in one step of 1 s, when each
/// of `players` pushes with 1. The push of each player adds up, so it is the number of players.
pub fn pushed(motion: &mut Script, players: usize) -> f64 {
    let mut world = World::new();
    for name in ["motion.position", "motion.velocity"] {
        world.add_part(name, Table::default());
    }
    world.add_part("time.step", Values(vec![1.0]));
    let entity = world.spawn();
    for name in ["motion.position", "motion.velocity"] {
        world.part_mut::<Table>(name).insert(entity, vec![0.0, 0.0]);
    }
    let mut host = Pushing(players, Pcg32::new(1, 2));
    motion.run_system("Move", &mut world, &mut host).unwrap();
    world.part::<Table>("motion.position").get(entity).unwrap()[0]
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
/// position of the first entity, and after the last, how many of the first five are alive. At the
/// end, a line gives what `SystemAsks` got for its questions about bodies and space, and what it
/// set, and lines give what `SystemPlays` got from UGAS, and how `SystemPlaysUnknown` failed.
pub fn systems(motion: &mut Script, mischief: &mut Script, ticks: u32) -> String {
    let mut log = String::new();
    let (mut world, first) = world();
    let mut players = Players {
        tick: 0,
        random: Pcg32::new(9, 3),
        controlled: BTreeMap::new(),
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
    // Added only now, so the hashes above don't change.
    world.add_part(ANSWERS, Values(vec![]));
    world.add_part(SETS, Values(vec![]));
    let result = mischief.run_system("SystemAsks", &mut world, &mut players);
    let answers = world.part::<Values>(ANSWERS).0.clone();
    let sets = world.part::<Values>(SETS).0.clone();
    let result = result.map_err(|f| f.to_string());
    writeln!(
        log,
        "SystemAsks: {result:?}, answers: {answers:?}, sets: {sets:?}"
    )
    .unwrap();
    world.add_part(PLAYED, Values(vec![]));
    // Two players control entities of mixed generations, whose order as an `Entity` isn't that of
    // their numbers, and a third one that is gone.
    let mut again = world.spawn();
    for _ in 0..3 {
        assert!(world.despawn(again));
        again = world.spawn();
    }
    let other = world.spawn();
    let mut controlled = BTreeMap::from([(again, 0), (other, 1)]);
    let in_order: Vec<u64> = controlled.keys().map(|e| e.to_bits()).collect();
    let mut numbers = in_order.clone();
    numbers.sort_unstable();
    assert_ne!(numbers, in_order, "the generations aren't mixed");
    assert!(!world.contains(first[0]));
    controlled.insert(first[0], 9);
    players.controlled = controlled;
    let result = mischief.run_system("SystemPlays", &mut world, &mut players);
    let played = world.part::<Values>(PLAYED).0.clone();
    let result = result.map_err(|f| f.to_string());
    writeln!(log, "SystemPlays: {result:?}, answers: {played:?}").unwrap();
    let result = mischief.run_system("SystemPlaysUnknown", &mut world, &mut players);
    let played = world.part::<Values>(PLAYED).0.clone();
    let result = result.map_err(|f| f.to_string());
    writeln!(log, "SystemPlaysUnknown: {result:?}, answers: {played:?}").unwrap();
    log
}
