use kepler_ecs::codec::{CodecError, Reader, Writer};
use kepler_ecs::{Component, Entity, Error, Part, Resource, Schedule, System, World};
use kepler_math::{Pcg32, Vec3};
use serde::{Deserialize, Serialize};
use std::cell::Cell;
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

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
fn worlds_and_columns_know_what_they_hold() {
    let mut w = empty();
    assert_eq!(w.entity_count(), 0);
    assert!(w.read::<Health>().is_empty());
    let [a, b, c] = [w.spawn(), w.spawn(), w.spawn()];
    for e in [a, b] {
        w.insert(e, Health { now: 1.0, max: 1.0 });
    }
    assert_eq!(w.entity_count(), 3);
    let holds = |w: &World| [a, b, c].map(|e| w.read::<Health>().contains(e));
    assert_eq!(holds(&w), [true, true, false]);
    assert_eq!(w.read::<Health>().len(), 2);

    w.despawn(a);
    assert_eq!(w.entity_count(), 2);
    assert_eq!(holds(&w), [false, true, false]);
    // Logs name an entity by its index and its generation.
    let again = w.spawn();
    assert_eq!(
        [a, again].map(|e| e.to_string()),
        ["0v1", "0v3"].map(String::from)
    );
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

/// A part that doesn't say what was touched is checked after each system.
#[test]
fn a_nan_in_a_part_with_its_own_storage_names_the_system_too() {
    let (mut schedule, mut world) = game_with_engines();
    let [engine, _] = ENGINES;
    schedule
        .add("poison", |w| {
            w.part_mut::<Engine>(ENGINES[0]).0[0].1 = f32::NAN;
        })
        .add("innocent", |_| {});
    assert_eq!(
        schedule.tick(&mut world),
        Err(Error::NonFinite {
            system: "poison".into(),
            part: engine.into()
        })
    );
}

/// Counts how often it is encoded, which is what a check for NaN costs.
#[derive(Clone, Default)]
struct Costly(Arc<AtomicU32>);
impl Serialize for Costly {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.fetch_add(1, Ordering::Relaxed);
        s.serialize_u8(0)
    }
}
impl<'de> Deserialize<'de> for Costly {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        u8::deserialize(d).map(|_| Self::default())
    }
}
impl Component for Costly {
    const NAME: &str = "test.costly";
}
#[derive(Serialize, Deserialize)]
struct CostlyResource(Costly);
impl Resource for CostlyResource {
    const NAME: &str = "test.costly_resource";
}

#[test]
fn only_what_a_system_used_is_checked() {
    let (component, resource) = (Costly::default(), Costly::default());
    let mut world = World::new();
    world.register::<Costly>();
    world.set_resource(CostlyResource(resource.clone()));
    let e = world.spawn();
    world.insert(e, component.clone());
    let mut schedule = Schedule::new();
    schedule
        .add("idle", |_| {})
        .add("component", |w| drop(w.read::<Costly>().iter()))
        .add("resource", |w| drop(w.resource::<CostlyResource>()))
        .add("idle too", |_| {});
    // Clears the marks of the setup.
    Schedule::new().tick(&mut world).unwrap();
    let counts = || [&component, &resource].map(|c| c.0.load(Ordering::Relaxed));
    let before = counts();
    schedule.tick(&mut world).unwrap();
    assert_eq!(counts(), before.map(|count| count + 1));
}

/// State that can be written through a shared reference.
#[derive(Serialize, Deserialize)]
struct Inner {
    cell: Cell<f32>,
    mutex: Mutex<f32>,
}
impl Component for Inner {
    const NAME: &str = "test.inner";
}
#[derive(Serialize, Deserialize)]
struct InnerResource(Inner);
impl Resource for InnerResource {
    const NAME: &str = "test.inner_resource";
}

#[test]
fn a_nan_written_through_a_read_names_the_system_too() {
    let inner = || Inner {
        cell: Cell::new(0.0),
        mutex: Mutex::new(0.0),
    };
    let poisons: [(System, &str); 4] = [
        (
            |w| {
                w.read::<Inner>()
                    .iter()
                    .for_each(|(_, i)| i.cell.set(f32::NAN))
            },
            Inner::NAME,
        ),
        (
            |w| {
                let first = Entity::from_bits(1 << 32);
                let column = w.read::<Inner>();
                column.get(first).unwrap().cell.set(f32::NAN);
            },
            Inner::NAME,
        ),
        (
            |w| {
                let column = w.write::<Inner>();
                column
                    .iter()
                    .for_each(|(_, i)| *i.mutex.lock().unwrap() = f32::NAN);
            },
            Inner::NAME,
        ),
        (
            |w| w.resource::<InnerResource>().0.cell.set(f32::NAN),
            InnerResource::NAME,
        ),
    ];
    for (poison, part) in poisons {
        let mut world = World::new();
        world.register::<Inner>();
        world.set_resource(InnerResource(inner()));
        let e = world.spawn();
        world.insert(e, inner());
        let mut schedule = Schedule::new();
        schedule
            .add("before", |_| {})
            .add("poison", poison)
            .add("after", |_| {});
        assert_eq!(
            schedule.tick(&mut world),
            Err(Error::NonFinite {
                system: "poison".into(),
                part: part.into()
            })
        );
    }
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

/// Like an engine that a step can leave in a state it can't save.
#[derive(Default)]
struct Jammed(bool);

impl Part for Jammed {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        if self.0 {
            return Err(CodecError::Invalid("jammed".into()));
        }
        out.value(&())
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        input.value::<()>()?;
        self.0 = false;
        Ok(())
    }
}

#[test]
fn a_codec_error_in_a_tick_names_the_system() {
    const PART: &str = "test.jammed";
    let mut world = World::new();
    world.add_part(PART, Jammed::default());
    let mut schedule = Schedule::new();
    schedule
        .add("first", |_| ())
        .add("jam", |w| w.part_mut::<Jammed>(PART).0 = true)
        .add("later", |_| ());
    let error = schedule.tick(&mut world).unwrap_err();
    assert_eq!(
        error,
        Error::Codec {
            system: "jam".into(),
            part: PART.into(),
            error: CodecError::Invalid("jammed".into()),
        }
    );
    assert!(error.to_string().contains("`jam`"), "{error}");
    assert_eq!(world.tick(), 0, "the tick stops at the error");
}

/// Like an engine that is loaded object by object: an error leaves it half loaded.
#[derive(Default)]
struct Engine(Vec<(Entity, f32)>);

const ENGINES: [&str; 2] = ["test.a_engine", "test.z_engine"];

impl Part for Engine {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&u32::try_from(self.0.len()).unwrap())?;
        self.0.iter().try_for_each(|object| out.value(object))
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.0.clear();
        for _ in 0..input.value::<u32>()? {
            self.0.push(input.value()?);
        }
        Ok(())
    }
    fn despawn(&mut self, entity: Entity) {
        self.0.retain(|(e, _)| *e != entity);
    }
    fn entities(&self) -> Vec<Entity> {
        self.0.iter().map(|(e, _)| *e).collect()
    }
}

/// Moves the engines and the components by each other, so a wrong part shows in the others too.
fn drive(world: &mut World) {
    let mut positions = world.write::<Position>();
    for name in ENGINES {
        let mut engine = world.part_mut::<Engine>(name);
        for (e, p) in positions.iter_mut() {
            if let Some((_, speed)) = engine.0.iter_mut().find(|(other, _)| *other == e) {
                *speed += p.0.x * 0.01;
                p.0.x -= *speed * 0.1;
            } else {
                engine.0.push((e, 1.0));
            }
        }
    }
}

fn game_with_engines() -> (Schedule, World) {
    let (mut schedule, mut world) = game();
    schedule.add("drive", drive);
    for name in ENGINES {
        world.add_part(name, Engine::default());
    }
    (schedule, world)
}

/// The snapshot with other bytes for one part, and a checksum that fits.
fn with_part(snapshot: &[u8], part: &str, change: fn(&mut Vec<u8>)) -> Vec<u8> {
    let mut input = Reader::new(&snapshot[16..]);
    let (tick, generations, free): (u64, Vec<u32>, Vec<u32>) = input.value().unwrap();
    let mut parts = vec![];
    while !input.is_empty() {
        let name: String = input.value().unwrap();
        let mut bytes = input.bytes().unwrap().to_vec();
        if name == part {
            change(&mut bytes);
        }
        parts.push((name, bytes));
    }
    let parts: Vec<_> = parts.iter().map(|(n, b)| (&**n, &**b)).collect();
    craft(tick, &generations, &free, &parts)
}

#[test]
fn a_refused_part_leaves_the_whole_world_as_it_was() {
    let (schedule, mut world) = game_with_engines();
    for _ in 0..30 {
        schedule.tick(&mut world).unwrap();
    }
    let before = world.save().unwrap();
    for _ in 0..60 {
        schedule.tick(&mut world).unwrap();
    }
    let other = world.save().unwrap();
    assert_eq!(with_part(&other, "none", Vec::clear), other);

    world.load(&before).unwrap();
    let hash = world.hash().unwrap();
    let names: Vec<_> = world.part_hashes().unwrap().into_keys().collect();
    let run = |world: &mut World| -> Vec<u64> {
        let tick = |_| {
            schedule.tick(world).unwrap();
            world.hash().unwrap()
        };
        (0..20).map(tick).collect()
    };
    let expected = run(&mut world);

    let damages: [fn(&mut Vec<u8>); 3] = [
        |bytes| bytes.push(0),
        |bytes| bytes.truncate(bytes.len() - 1),
        |bytes| bytes.clear(),
    ];
    let mut refused = 0;
    for name in names.into_iter().filter(|n| *n != "world") {
        for damage in damages {
            world.load(&before).unwrap();
            match world.load(&with_part(&other, &name, damage)) {
                Err(Error::Codec { part, .. }) => assert_eq!(part, name),
                result => panic!("{name}: {result:?}"),
            }
            assert_eq!(world.hash().unwrap(), hash, "{name}");
            assert_eq!(world.save().unwrap(), before, "{name}");
            assert_eq!(run(&mut world), expected, "{name}");
            refused += 1;
        }
    }
    assert_eq!(refused, 6 * damages.len());
}

/// There are no bytes to go back to, and half a part must not pass for a good one.
#[test]
fn a_part_that_could_not_be_saved_is_lost_until_a_load() {
    let (schedule, mut world) = game_with_engines();
    schedule.tick(&mut world).unwrap();
    let good = world.save().unwrap();
    let [first, last] = ENGINES;
    world.part_mut::<Engine>(first).0[0].1 = f32::NAN;

    // A component is refused before the engines change, so the world only has its NaN.
    let bad = with_part(&good, Health::NAME, |bytes| bytes.push(0));
    assert!(world.load(&bad).is_err());
    assert!(matches!(world.save(), Err(Error::NonFinite { .. })));

    let bad = with_part(&good, last, |bytes| bytes.push(0));
    assert!(world.load(&bad).is_err());
    let lost = |system: &str| Error::Codec {
        system: system.into(),
        part: first.into(),
        error: CodecError::Invalid("a refused snapshot left it half loaded".into()),
    };
    assert_eq!(world.save(), Err(lost("unknown")));
    assert_eq!(world.hash(), Err(lost("unknown")));
    assert_eq!(world.part_hashes(), Err(lost("unknown")));
    assert_eq!(schedule.tick(&mut world), Err(lost("before the tick")));

    world.load(&good).unwrap();
    assert_eq!(world.save().unwrap(), good);
    schedule.tick(&mut world).unwrap();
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
        .filter(|(k, v)| after[*k] != **v)
        .map(|(k, _)| k.as_str())
        .collect();
    assert_eq!(changed, ["test.random"]);
}

/// The entities are the same, but the next one spawned is not.
#[test]
fn part_hashes_see_the_free_list_and_the_tick() {
    let build = |swap: bool| {
        let mut w = empty();
        let (a, b) = (w.spawn(), w.spawn());
        for e in if swap { [b, a] } else { [a, b] } {
            w.despawn(e);
        }
        w
    };
    let changed = |a: &World, b: &World| -> Vec<String> {
        assert_ne!(a.hash(), b.hash());
        let (a, b) = (a.part_hashes().unwrap(), b.part_hashes().unwrap());
        a.keys().filter(|k| a[*k] != b[*k]).cloned().collect()
    };
    let (a, mut b) = (build(false), build(true));
    assert_eq!(changed(&a, &b), ["world"]);

    b = build(false);
    assert_eq!(a.part_hashes(), b.part_hashes());
    Schedule::new().tick(&mut b).unwrap();
    assert_eq!(changed(&a, &b), ["world"]);
}

#[test]
#[should_panic(expected = "`world` names the world's own state")]
fn no_part_hides_the_hash_of_the_world() {
    World::new().add_part("world", Opaque::default());
}

/// Every documented panic of a world and a schedule, caught by the caller.
#[test]
fn a_caught_panic_changes_nothing() {
    /// Takes the name of a component of another type.
    #[derive(Serialize, Deserialize)]
    struct Impostor(u8);
    impl Component for Impostor {
        const NAME: &str = Health::NAME;
    }
    impl Resource for Impostor {
        const NAME: &str = Health::NAME;
    }

    let (mut schedule, mut world) = game();
    schedule.tick(&mut world).unwrap();
    let good = world.save().unwrap();
    let actions: [fn(&mut World); 11] = [
        |w| w.register::<Health>(),
        |w| w.register::<Impostor>(),
        |w| w.add_part(Health::NAME, Opaque::default()),
        |w| w.add_part("world", Opaque::default()),
        |w| w.set_resource(Impostor(0)),
        |w| drop(w.write::<Impostor>()),
        |w| drop(w.write::<Inner>()),
        |w| {
            w.insert(Entity::from_bits(0), Health { now: 1.0, max: 1.0 });
        },
        |w| {
            w.insert(Entity::from_bits(1 << 32), Impostor(0));
        },
        |w| {
            w.remove::<Impostor>(Entity::from_bits(1 << 32));
        },
        |w| {
            let _reading = w.read::<Health>();
            drop(w.write::<Health>());
        },
    ];
    for (i, action) in actions.into_iter().enumerate() {
        let caught = catch_unwind(AssertUnwindSafe(|| action(&mut world)));
        assert!(caught.is_err(), "action {i} must panic");
        assert_eq!(world.save().unwrap(), good, "action {i}");
        // The part kept its type too.
        assert!(!world.read::<Health>().is_empty());
    }

    let twice = catch_unwind(AssertUnwindSafe(|| {
        schedule.add("aim", |_| {});
    }));
    assert!(twice.is_err());
    assert!(schedule.names().eq(["spawn", "aim", "fight", "die"]));
}

/// The message is all that a game's author gets to find the two types.
#[test]
#[should_panic(expected = "`test.health` is registered with another type than")]
fn a_part_of_another_type_is_named() {
    let mut world = World::new();
    world.add_part(Health::NAME, Opaque::default());
    drop(world.read::<Health>());
}

#[test]
fn errors_name_what_is_wrong() {
    let part = || "test.health".to_owned();
    let codec = |error| Error::Codec {
        system: "jam".into(),
        part: part(),
        error,
    };
    let system = "poison".into();
    for (error, words) in [
        (
            Error::NonFinite {
                system,
                part: part(),
            },
            &["poison", "test.health", "NaN"][..],
        ),
        (codec(CodecError::NonFinite), &["jam", "test.health", "NaN"]),
        (
            codec(CodecError::Short),
            &["jam", "test.health", "too early"],
        ),
        (
            codec(CodecError::Invalid("not a bool".into())),
            &["jam", "test.health", "not a bool"],
        ),
        (Error::NotASnapshot, &["not a snapshot"]),
        (
            Error::OtherParts {
                missing: vec!["test.a".into()],
                unknown: vec!["test.b".into()],
            },
            &["lacks [\"test.a\"]", "unknown [\"test.b\"]"],
        ),
    ] {
        let text = error.to_string();
        for word in words {
            assert!(text.contains(word), "{word}: {text}");
        }
    }
}

/// A caller that ignores the error must not get a good tick with a NaN in the state.
#[test]
fn a_nan_is_reported_until_it_is_gone() {
    let poisons: [(System, &str); 2] = [
        (
            |w| {
                w.write::<Inner>()
                    .iter_mut()
                    .for_each(|(_, i)| i.cell.set(f32::NAN))
            },
            Inner::NAME,
        ),
        (
            |w| w.resource_mut::<InnerResource>().0.cell.set(f32::NAN),
            InnerResource::NAME,
        ),
    ];
    for (poison, part) in poisons {
        let inner = || Inner {
            cell: Cell::new(0.0),
            mutex: Mutex::new(0.0),
        };
        let mut world = World::new();
        world.register::<Inner>();
        world.set_resource(InnerResource(inner()));
        let e = world.spawn();
        world.insert(e, inner());
        let good = world.save().unwrap();
        poison(&mut world);
        for _ in 0..3 {
            assert_eq!(
                Schedule::new().tick(&mut world),
                Err(Error::NonFinite {
                    system: "before the tick".into(),
                    part: part.into()
                })
            );
        }
        assert_eq!(world.tick(), 0);
        world.load(&good).unwrap();
        Schedule::new().tick(&mut world).unwrap();
    }
}

/// A headless runner moves worlds to other cores. This fails to compile if one can't go.
const _: () = {
    const fn can_move<T: Send>() {}
    can_move::<World>();
    can_move::<Schedule>();
};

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
        craft(7, &[0], &[0], &[]),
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
                system: "unknown".into(),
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

#[test]
fn repeated_or_unordered_parts_are_refused() {
    let mut w = World::new();
    w.add_part("test.a", Opaque::default());
    w.add_part("test.b", Opaque::default());
    let (one, two) = ([1, 0, 0, 0, 1, 0, 0, 0], [1, 0, 0, 0, 2, 0, 0, 0]);
    let good = craft(0, &[], &[], &[("test.a", &one), ("test.b", &two)]);
    w.load(&good).unwrap();
    for parts in [
        &[("test.a", &two[..]), ("test.a", &one), ("test.b", &two)][..],
        &[("test.a", &one), ("test.b", &one), ("test.b", &two)],
        &[("test.b", &two), ("test.a", &one)],
    ] {
        assert_eq!(w.load(&craft(0, &[], &[], parts)), Err(Error::NotASnapshot));
        assert_eq!(w.save().unwrap(), good);
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Scores(BTreeMap<u8, u8>);
impl Resource for Scores {
    const NAME: &str = "test.scores";
}

/// The map decodes, but a save would write other bytes.
#[test]
fn bytes_no_save_writes_are_refused() {
    let mut w = World::new();
    w.set_resource(Scores::default());
    let snapshot = |map: &[u8]| craft(0, &[], &[], &[("test.scores", map)]);
    let good = snapshot(&[2, 0, 0, 0, 1, 7, 2, 8]);
    w.load(&good).unwrap();
    assert_eq!(w.save().unwrap(), good);
    for (map, why) in [
        (&[2, 0, 0, 0, 1, 7, 1, 8][..], "not the bytes a save writes"),
        (&[2, 0, 0, 0, 2, 8, 1, 7], "not the bytes a save writes"),
        (&[1, 0, 0, 0, 1, 7, 0], "bytes left over"),
    ] {
        assert_eq!(
            w.load(&snapshot(map)),
            Err(Error::Codec {
                system: "unknown".into(),
                part: "test.scores".into(),
                error: CodecError::Invalid(why.into()),
            })
        );
    }
}

/// A component without data. Its rows cost the bytes of their entities, so it needs no limit.
#[derive(Serialize, Deserialize)]
struct Tag;
impl Component for Tag {
    const NAME: &str = "test.tag";
}

#[test]
fn a_component_without_data_is_saved() {
    let mut w = World::new();
    w.register::<Tag>();
    let e = w.spawn();
    w.insert(e, Tag);
    let good = w.save().unwrap();
    w.remove::<Tag>(e);
    w.load(&good).unwrap();
    assert!(w.read::<Tag>().contains(e));
    assert_eq!(w.save().unwrap(), good);
}

/// The lengths a snapshot announces are checked before anything is counted or allocated.
#[test]
fn crafted_lengths_are_refused() {
    let long = u32::MAX.to_le_bytes();
    let mut w = World::new();
    w.register::<Tag>();
    let column = craft(0, &[1], &[], &[(Tag::NAME, &long)]);
    let short = |part: &str| {
        Err(Error::Codec {
            system: "unknown".into(),
            part: part.into(),
            error: CodecError::Short,
        })
    };
    assert_eq!(w.load(&column), short(Tag::NAME));

    // The entity table, then the free list.
    for head in [
        [&[0; 8][..], &long].concat(),
        [&[0; 12][..], &long].concat(),
    ] {
        let mut bytes = b"KPLR\x01\0\0\0".to_vec();
        bytes.extend(xxhash_rust::xxh3::xxh3_64(&head).to_le_bytes());
        bytes.extend(head);
        assert_eq!(w.load(&bytes), short("world"));
    }
}

/// Refers to entities, but forgets to drop them when they despawn.
#[derive(Default)]
struct Forgetful(Vec<Entity>);

impl Part for Forgetful {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.0)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.0 = input.value()?;
        Ok(())
    }
    fn entities(&self) -> Vec<Entity> {
        self.0.clone()
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Units(Vec<()>);
impl Resource for Units {
    const NAME: &str = "test.units";
}

#[derive(Default, Serialize, Deserialize)]
struct Nested(Option<Box<Nested>>);
impl Resource for Nested {
    const NAME: &str = "test.nested";
}

/// A world saves and hashes if and only if the snapshot loads, and then it hashes the same.
#[test]
fn what_saves_also_loads() {
    const PART: &str = "test.forgetful";
    const LAST_TICK: u64 = u64::MAX / 2;

    fn world() -> World {
        let mut w = empty();
        w.add_part(PART, Forgetful::default());
        w.set_resource(Units::default());
        w.set_resource(Nested::default());
        w
    }
    fn refer(w: &mut World) -> Entity {
        let e = w.spawn();
        w.part_mut::<Forgetful>(PART).0.push(e);
        e
    }
    /// Loads another tick and entity table, with all parts empty.
    fn load_head(w: &mut World, tick: u64, generations: &[u32]) {
        let mut parts = vec![];
        for (name, size) in [
            (PART, 4),
            (Health::NAME, 4),
            (Nested::NAME, 1),
            (Position::NAME, 4),
        ] {
            parts.push((name, vec![0; size]));
        }
        let mut random = Writer::new();
        random.value(&Random(Pcg32::new(1, 1))).unwrap();
        parts.push((Random::NAME, random.into_bytes()));
        parts.push((Target::NAME, vec![0; 4]));
        parts.push((Units::NAME, vec![0; 4]));
        let parts: Vec<_> = parts.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        w.load(&craft(tick, generations, &[], &parts)).unwrap();
    }
    fn nest(w: &mut World, depth: usize) {
        let nested = (0..depth).fold(Nested(None), |n, _| Nested(Some(Box::new(n))));
        w.set_resource(nested);
    }

    // What happens to the world, and the part that can't be saved then.
    type Case = (&'static str, fn(&mut World), Option<&'static str>);
    let cases: [Case; 16] = [
        ("nothing", |_| {}, None),
        (
            "a reference",
            |w| {
                refer(w);
            },
            None,
        ),
        (
            "a reference to a despawned entity",
            |w| {
                let e = refer(w);
                w.despawn(e);
            },
            Some(PART),
        ),
        (
            "a reference to an entity whose index lives on",
            |w| {
                let e = refer(w);
                w.despawn(e);
                w.spawn();
            },
            Some(PART),
        ),
        (
            "a reference to an entity that never lived",
            |w| {
                w.part_mut::<Forgetful>(PART)
                    .0
                    .push(Entity::from_bits(u64::MAX));
            },
            Some(PART),
        ),
        (
            "a stale entity in a component, which is allowed",
            |w| {
                let (a, b) = (w.spawn(), w.spawn());
                w.insert(a, Target(b));
                w.despawn(b);
            },
            None,
        ),
        (
            "a column from another world",
            |w| {
                let mut other = empty();
                let e = other.spawn();
                other.insert(e, Health { now: 1.0, max: 1.0 });
                std::mem::swap(&mut *w.write::<Health>(), &mut *other.write::<Health>());
            },
            Some(Health::NAME),
        ),
        (
            "a NaN",
            |w| {
                let e = w.spawn();
                let now = f64::NAN;
                w.insert(e, Health { now, max: 1.0 });
            },
            Some(Health::NAME),
        ),
        ("the last tick", |w| load_head(w, LAST_TICK, &[]), None),
        (
            "a tick after the last",
            |w| {
                load_head(w, LAST_TICK, &[]);
                Schedule::new().tick(w).unwrap();
            },
            Some("world"),
        ),
        (
            "a retired index",
            |w| {
                load_head(w, 0, &[u32::MAX - 2]);
                assert!(w.despawn(Entity::from_bits(u64::from(u32::MAX - 2) << 32)));
                w.spawn();
            },
            None,
        ),
        ("no units", |w| w.set_resource(Units(vec![])), None),
        (
            "elements without bytes",
            |w| w.set_resource(Units(vec![()])),
            Some(Units::NAME),
        ),
        // Each level is a struct and a `Some`.
        ("the deepest nesting", |w| nest(w, 63), None),
        ("too deep nesting", |w| nest(w, 64), Some(Nested::NAME)),
        (
            "a refused load",
            |w| {
                let mut other = world();
                refer(&mut other);
                let mut bytes = other.save().unwrap();
                // Cuts the last part, `test.units`, short.
                let length = bytes.len() - 8;
                bytes.truncate(length);
                bytes.extend([0; 4]);
                let sum = xxhash_rust::xxh3::xxh3_64(&bytes[16..]);
                bytes[8..16].copy_from_slice(&sum.to_le_bytes());
                assert!(matches!(w.load(&bytes), Err(Error::Codec { .. })));
            },
            None,
        ),
    ];
    for (case, act, bad) in cases {
        let mut w = world();
        act(&mut w);
        let saved = w.save();
        assert_eq!(w.hash().err(), saved.clone().err(), "{case}");
        assert_eq!(w.part_hashes().err(), saved.clone().err(), "{case}");
        match (saved, bad) {
            (Ok(bytes), None) => {
                let (hash, parts) = (w.hash(), w.part_hashes());
                for w in [&mut w, &mut world()] {
                    assert_eq!(w.load(&bytes), Ok(()), "{case}");
                    assert_eq!(w.save().as_ref(), Ok(&bytes), "{case}");
                    assert_eq!(w.hash(), hash, "{case}");
                    assert_eq!(w.part_hashes(), parts, "{case}");
                }
            }
            (Err(Error::Codec { part, .. } | Error::NonFinite { part, .. }), Some(bad)) => {
                assert_eq!(part, bad, "{case}");
            }
            (saved, _) => {
                let loaded = saved.and_then(|bytes| world().load(&bytes));
                panic!("{case}: must fail in {bad:?}, but loading what it saved gave {loaded:?}");
            }
        }
    }
}

/// What a project file names, so the name is only known at run time.
fn runtime_name(stem: &str, n: usize) -> String {
    format!("test.{stem}_{n}")
}

/// A process that makes a world per match or per playtest makes it again and again. The world owns
/// a name that came as a `String` and drops it with itself, so nothing has to leak the name.
#[test]
fn a_part_named_at_run_time_belongs_to_the_world() {
    let mut fixed = World::new();
    fixed.add_part("test.engine_0", Opaque { values: vec![7] });
    let (bytes, hash) = (fixed.save().unwrap(), fixed.hash().unwrap());

    for _ in 0..1000 {
        let mut world = World::new();
        world.add_part(runtime_name("engine", 0), Opaque { values: vec![] });
        world.load(&bytes).unwrap();
        assert_eq!(world.hash(), Ok(hash));
        assert_eq!(world.part::<Opaque>("test.engine_0").values, [7]);
        assert_eq!(world.save().unwrap(), bytes);
    }
}

/// Snapshot bytes and the hash follow the order of the parts, so a world must not keep owned and
/// static names in two groups: the same names give the same bytes however they came.
#[test]
fn owned_and_static_names_share_one_order() {
    let mut mixed = World::new();
    mixed.add_part(runtime_name("c", 1), Opaque { values: vec![3] });
    mixed.add_part("test.b_1", Opaque { values: vec![2] });
    mixed.add_part(runtime_name("a", 1), Opaque { values: vec![1] });
    let mut fixed = World::new();
    fixed.add_part("test.b_1", Opaque { values: vec![2] });
    fixed.add_part("test.a_1", Opaque { values: vec![1] });
    fixed.add_part("test.c_1", Opaque { values: vec![3] });

    assert_eq!(mixed.save().unwrap(), fixed.save().unwrap());
    assert_eq!(mixed.hash().unwrap(), fixed.hash().unwrap());
    let names: Vec<_> = mixed.part_hashes().unwrap().into_keys().collect();
    assert_eq!(names, ["test.a_1", "test.b_1", "test.c_1", "world"]);
}

#[test]
fn an_owned_name_can_not_take_a_static_one() {
    let twice = catch_unwind(|| {
        let mut world = World::new();
        world.add_part("test.engine_0", Opaque::default());
        world.add_part(runtime_name("engine", 0), Opaque::default());
    });
    assert!(twice.is_err());
    let own = catch_unwind(|| World::new().add_part(String::from("world"), Opaque::default()));
    assert!(own.is_err());
}

/// The name of a lost part, which the world has to keep after the load that lost it.
#[test]
fn a_lost_part_named_at_run_time_is_named_in_the_error() {
    let mut world = World::new();
    let entity = world.spawn();
    let [first, last] = [runtime_name("a_engine", 0), runtime_name("z_engine", 0)];
    world.add_part(first.clone(), Engine::default());
    world.add_part(last.clone(), Engine::default());
    let good = world.save().unwrap();
    world.part_mut::<Engine>(&first).0.push((entity, f32::NAN));

    let bad = with_part(&good, &last, |bytes| bytes.push(0));
    assert!(world.load(&bad).is_err());
    let Err(Error::Codec { part, .. }) = world.save() else {
        panic!("a lost part must stop a save");
    };
    assert_eq!(part, first);
    world.load(&good).unwrap();
    assert_eq!(world.save().unwrap(), good);
}
