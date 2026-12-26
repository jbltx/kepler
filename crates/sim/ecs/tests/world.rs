use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Component, Entity, Error, Part, Resource, Schedule, World};
use kepler_math::{Pcg32, Vec3};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Position(Vec3);
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Health {
    now: f64,
    max: f64,
}
/// Refers to another entity, which may be gone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Target(Entity);
#[derive(Serialize, Deserialize)]
struct Random(Pcg32);

impl Component for Position {
    const NAME: &str = "test.position";
}
impl Component for Health {
    const NAME: &str = "test.health";
}
impl Component for Target {
    const NAME: &str = "test.target";
}
impl Resource for Random {
    const NAME: &str = "test.random";
}

fn spawn(world: &mut World) {
    for _ in 0..3 {
        let e = world.spawn();
        let (x, hp, armed) = {
            let r = &mut world.resource_mut::<Random>().0;
            (
                r.next_f32() * 100.0,
                5.0 + f64::from(r.next_f32()) * 40.0,
                r.next_u32().is_multiple_of(2),
            )
        };
        world.insert(e, Position(Vec3::new(x, 0.0, 0.0)));
        world.insert(e, Health { now: hp, max: hp });
        if armed {
            world.insert(e, Target(e));
        }
    }
}

/// Depends on row order: each target is the previous row.
fn aim(world: &mut World) {
    let mut previous = None;
    let (positions, mut targets) = (world.read::<Position>(), world.write::<Target>());
    for (e, _) in positions.iter() {
        if let (Some(target), Some(previous)) = (targets.get_mut(e), previous) {
            target.0 = previous;
        }
        previous = Some(e);
    }
}

fn fight(world: &mut World) {
    let (targets, mut health, mut positions) = (
        world.read::<Target>(),
        world.write::<Health>(),
        world.write::<Position>(),
    );
    let mut random = world.resource_mut::<Random>();
    for (e, target) in targets.iter() {
        if let Some(h) = health.get_mut(target.0) {
            h.now -= f64::from(random.0.next_f32()) * 3.0;
        }
        if let Some(p) = positions.get_mut(e) {
            p.0 += Vec3::new(random.0.next_f32() - 0.5, 0.25, 0.0);
        }
    }
}

fn die(world: &mut World) {
    let dead: Vec<Entity> = world
        .read::<Health>()
        .iter()
        .filter(|(_, h)| h.now <= 0.0)
        .map(|(e, _)| e)
        .collect();
    for e in dead {
        world.despawn(e);
    }
}

fn game() -> (Schedule, World) {
    let mut schedule = Schedule::new();
    schedule
        .add("spawn", spawn)
        .add("aim", aim)
        .add("fight", fight)
        .add("die", die);
    (schedule, empty())
}

fn empty() -> World {
    let mut world = World::new();
    world.register::<Position>();
    world.register::<Health>();
    world.register::<Target>();
    world.set_resource(Random(Pcg32::new(42, 0)));
    world
}

#[test]
fn a_restore_at_any_tick_continues_with_equal_hashes() {
    let (schedule, mut world) = game();
    let (mut saves, mut hashes) = (vec![], vec![]);
    for _ in 0..300 {
        saves.push(world.save().unwrap());
        schedule.tick(&mut world).unwrap();
        hashes.push(world.hash().unwrap());
    }
    assert!(
        world.entity_count() < 700,
        "entities must also die for this test to mean something"
    );

    for (tick, save) in saves.iter().enumerate() {
        // Into the world as the last round left it, and into a new one.
        let mut fresh = empty();
        for world in [&mut world, &mut fresh] {
            world.load(save).unwrap();
            assert_eq!(&world.save().unwrap(), save);
            for expected in hashes.iter().skip(tick).take(20) {
                schedule.tick(world).unwrap();
                assert_eq!(world.hash().unwrap(), *expected, "restored at {tick}");
            }
        }
    }
}

/// The same number on x64, arm64 and wasm32. It only changes when the encoding or the test does.
#[test]
fn golden_hash() {
    let (schedule, mut world) = game();
    for _ in 0..300 {
        schedule.tick(&mut world).unwrap();
    }
    assert_eq!(
        format!("{:016x}", world.hash().unwrap()),
        "6c76b97ccd065a0e"
    );
}

#[test]
fn registration_order_does_not_show() {
    let mut a = World::new();
    a.register::<Position>();
    a.register::<Health>();
    let mut b = World::new();
    b.register::<Health>();
    b.register::<Position>();
    assert_eq!(a.save(), b.save());
}

#[test]
fn row_order_is_state() {
    let build = |swap: bool| {
        let mut w = empty();
        let (a, b) = (w.spawn(), w.spawn());
        let order = if swap { [b, a] } else { [a, b] };
        for e in order {
            w.insert(e, Health { now: 1.0, max: 1.0 });
        }
        w.hash().unwrap()
    };
    assert_ne!(build(false), build(true));
}

#[test]
fn stale_entities_reach_nothing() {
    let mut w = empty();
    let old = w.spawn();
    w.insert(old, Health { now: 1.0, max: 1.0 });
    assert!(w.despawn(old));
    assert!(!w.despawn(old));
    let new = w.spawn();
    w.insert(new, Health { now: 2.0, max: 2.0 });
    assert_ne!(old, new);
    assert_eq!(w.read::<Health>().get(old), None);
    assert_eq!(w.remove::<Health>(old), None);
    assert_eq!(w.read::<Health>().len(), 1);
    assert_eq!(Entity::from_bits(new.to_bits()), new);
}

#[test]
fn a_nan_names_the_system_that_wrote_it() {
    let (mut schedule, mut world) = game();
    schedule.add("poison", |w| {
        if w.tick() == 3 {
            for (_, h) in w.write::<Health>().iter_mut() {
                h.now /= 0.0;
            }
        }
    });
    schedule.add("innocent", |w| drop(w.write::<Health>()));
    let error = (0..10)
        .find_map(|_| schedule.tick(&mut world).err())
        .unwrap();
    assert_eq!(
        error,
        Error::NonFinite {
            system: "poison".into(),
            part: "test.health".into()
        }
    );
    assert_eq!(world.tick(), 3);
    assert!(world.save().is_err() && world.hash().is_err());
}

#[test]
fn a_bad_snapshot_changes_nothing() {
    let (schedule, mut world) = game();
    for _ in 0..5 {
        schedule.tick(&mut world).unwrap();
    }
    let good = world.save().unwrap();
    for at in [0, 5, 9, 16, good.len() / 2, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        assert_eq!(world.load(&bad), Err(Error::NotASnapshot));
    }
    assert_eq!(
        world.load(&good[..good.len() - 1]),
        Err(Error::NotASnapshot)
    );
    assert_eq!(world.load(&[]), Err(Error::NotASnapshot));

    let mut other = World::new();
    other.register::<Health>();
    let error = world.load(&other.save().unwrap()).unwrap_err();
    let missing = ["test.position", "test.random", "test.target"]
        .map(String::from)
        .to_vec();
    assert_eq!(
        error,
        Error::OtherParts {
            missing,
            unknown: vec![]
        }
    );
    assert_eq!(world.save().unwrap(), good);
}

/// Stands in for a physics world: state behind an interface of its own.
#[derive(Default)]
struct Opaque {
    values: Vec<u32>,
}

impl Part for Opaque {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.values)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.values = input.value()?;
        Ok(())
    }
}

#[test]
fn a_part_with_its_own_storage_is_saved_too() {
    let mut w = World::new();
    w.add_part("test.opaque", Opaque::default());
    let (before, hash) = (w.save().unwrap(), w.hash().unwrap());
    w.part_mut::<Opaque>("test.opaque").values.push(7);
    assert_ne!(w.hash().unwrap(), hash);
    w.load(&before).unwrap();
    assert_eq!(w.hash().unwrap(), hash);
    assert!(w.part::<Opaque>("test.opaque").values.is_empty());
}

#[test]
fn part_hashes_point_at_the_difference() {
    let (schedule, mut world) = game();
    schedule.tick(&mut world).unwrap();
    let before = world.part_hashes().unwrap();
    world.resource_mut::<Random>().0.next_u32();
    let after = world.part_hashes().unwrap();
    let changed: Vec<_> = before
        .iter()
        .filter(|(k, v)| after[**k] != **v)
        .map(|(k, _)| *k)
        .collect();
    assert_eq!(changed, ["test.random"]);
}

/// A snapshot with a good checksum, whatever it holds.
fn craft(tick: u64, generations: &[u32], free: &[u32], parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut body = Writer::new();
    body.value(&(tick, generations, free)).unwrap();
    for (name, bytes) in parts {
        body.value(name).unwrap();
        body.bytes(bytes).unwrap();
    }
    let mut out = b"KPLR\x01\0\0\0".to_vec();
    out.extend(xxhash_rust::xxh3::xxh3_64(body.as_bytes()).to_le_bytes());
    out.extend(body.as_bytes());
    out
}

#[test]
fn a_crafted_entity_table_is_refused() {
    let mut w = World::new();
    w.load(&craft(7, &[1, 2], &[1], &[])).unwrap();
    let good = w.save().unwrap();
    for bad in [
        craft(7, &[u32::MAX], &[], &[]),
        craft(7, &[u32::MAX - 1], &[0], &[]),
        craft(u64::MAX, &[1, 2], &[1], &[]),
    ] {
        assert_eq!(w.load(&bad), Err(Error::NotASnapshot));
        assert_eq!(w.save().unwrap(), good);
    }
}

/// The small index comes first: without the check it fails here, before the others take 16 GiB.
#[test]
fn a_crafted_entity_index_allocates_nothing() {
    for index in [1u32, u32::MAX - 1, u32::MAX] {
        let mut column = Writer::new();
        column
            .value(&(vec![(index, 1u32)], 1.0f64, 1.0f64))
            .unwrap();
        let mut w = World::new();
        w.register::<Health>();
        let bytes = craft(0, &[1], &[], &[("test.health", column.as_bytes())]);
        assert_eq!(
            w.load(&bytes),
            Err(Error::Codec {
                part: "test.health".into(),
                error: CodecError::Invalid("a repeated or impossible entity".into()),
            })
        );
    }
}

#[test]
fn a_crafted_random_stream_is_refused() {
    let mut w = World::new();
    w.set_resource(Random(Pcg32::new(42, 0)));
    let mut stream = Writer::new();
    stream.value(&(0u64, 0u64, 0u64)).unwrap();
    let bytes = craft(0, &[], &[], &[("test.random", stream.as_bytes())]);
    assert!(matches!(w.load(&bytes), Err(Error::Codec { .. })));
}
