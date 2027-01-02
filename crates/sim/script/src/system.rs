//! The parts of the world that a system of a script uses, and the checks of each access.

use std::collections::BTreeMap;

use kepler_ecs::{
    Entity, Part, World,
    codec::{CodecError, Reader, Writer},
};

use kepler_sdk::abi::{Ask, Gameplay};

use crate::{Error, call::Budget};

/// How a game answers what a system asks about bodies and space: an [`Ask`], the entity and the
/// other one that it names or 0, and its numbers, which are finite. The bytes are as [`Ask`] says.
/// The world is the game's, during the call.
pub type Space = fn(&World, Ask, Entity, Entity, &[f64]) -> Result<Vec<u8>, Error>;

/// How a game reads and changes the attributes, tags and effects of an entity for a system: a
/// [`Gameplay`], the entity, and the name of an attribute, a tag or an effect. The bytes are as
/// [`Gameplay`] says. The world is the game's, during the call.
pub type Play = fn(&mut World, Gameplay, Entity, &str) -> Result<Vec<u8>, Error>;

/// The components of one name that scripts use: a list of numbers for each entity that has one.
/// A game adds it to the world with [`World::add_part`] under that name.
#[derive(Default)]
pub struct Table {
    rows: BTreeMap<Entity, Vec<f64>>,
}

impl Table {
    /// Adds or replaces the value of an entity, as a script would. Nothing checks for a NaN.
    pub fn insert(&mut self, entity: Entity, value: Vec<f64>) {
        self.rows.insert(entity, value);
    }

    #[must_use]
    pub fn get(&self, entity: Entity) -> Option<&[f64]> {
        self.rows.get(&entity).map(Vec::as_slice)
    }
}

impl Part for Table {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.rows)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.rows = input.value()?;
        Ok(())
    }
    fn load_apart(&self, input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        let rows = input.value()?;
        Ok(Some(Box::new(Self { rows })))
    }
    fn despawn(&mut self, entity: Entity) {
        self.rows.remove(&entity);
    }
    fn entities(&self) -> Vec<Entity> {
        self.rows.keys().copied().collect()
    }
}

/// A resource that scripts use: one list of numbers.
#[derive(Default)]
pub struct Values(pub Vec<f64>);

impl Part for Values {
    fn save(&self, out: &mut Writer) -> Result<(), CodecError> {
        out.value(&self.0)
    }
    fn load(&mut self, input: &mut Reader<'_>) -> Result<(), CodecError> {
        self.0 = input.value()?;
        Ok(())
    }
    fn load_apart(&self, input: &mut Reader<'_>) -> Result<Option<Box<dyn Part>>, CodecError> {
        Ok(Some(Box::new(Self(input.value()?))))
    }
}

/// A part of the world that a system declares.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Access {
    Component(String),
    Resource(String),
}

impl Access {
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Component(name) | Self::Resource(name) => name,
        }
    }

    /// Whether the world has it, with the type that scripts use.
    pub(crate) fn exists(&self, world: &World) -> bool {
        match self {
            Self::Component(name) => world.has_part::<Table>(name),
            Self::Resource(name) => world.has_part::<Values>(name),
        }
    }
}

/// What a call of a system may touch. Copied into the call, so the checks are the same for wasm and
/// for native code.
pub struct Tick {
    /// Those that it reads first, then those that it writes.
    pub parts: Vec<(Access, bool)>,
    pub actions: Vec<BTreeMap<String, f64>>,
    /// The player who controls each entity that some player controls, as
    /// [`crate::SystemHost::controlled`] says.
    pub controlled: BTreeMap<Entity, u32>,
    /// The game's world, for the time of the call.
    pub world: World,
    /// `None` if the game has no bodies.
    pub space: Option<Space>,
    /// `None` if the game has no UGAS.
    pub play: Option<Play>,
}

/// The tick of the call. Only a system has one, and a world.
pub fn tick(tick: &mut Option<Box<Tick>>) -> Result<&mut Tick, Error> {
    let why = || Error::Crashed("only a system can use the world".into());
    tick.as_deref_mut().ok_or_else(why)
}

impl Tick {
    fn part(&mut self, index: u32, write: bool) -> Result<(&Access, &mut World), Error> {
        let world = &mut self.world;
        let found = usize::try_from(index).ok().and_then(|i| self.parts.get(i));
        let Some((access, writes)) = found else {
            let why = format!("the system didn't declare part {index}");
            return Err(Error::Crashed(why));
        };
        if write && !writes {
            return Err(Error::ReadOnly(access.name().into()));
        }
        Ok((access, world))
    }

    fn component(&mut self, index: u32, write: bool) -> Result<(String, &mut World), Error> {
        match self.part(index, write)? {
            (Access::Component(name), world) => Ok((name.clone(), world)),
            (Access::Resource(name), _) => Err(Error::Crashed(format!(
                "`{name}` is a resource, not a component"
            ))),
        }
    }

    /// Pays for the bytes before it makes them, so a large table can't fill the host's memory.
    pub fn entities(&mut self, index: u32, budget: &mut Budget) -> Result<Vec<u8>, Error> {
        let (name, world) = self.component(index, false)?;
        let table = world.part::<Table>(&name);
        budget.pay(table.rows.len().saturating_mul(8))?;
        Ok(table
            .rows
            .keys()
            .flat_map(|e| e.to_bits().to_le_bytes())
            .collect())
    }

    pub fn has(&mut self, index: u32, entity: u64) -> Result<bool, Error> {
        let (name, world) = self.component(index, false)?;
        let table = world.part::<Table>(&name);
        Ok(table.rows.contains_key(&Entity::from_bits(entity)))
    }

    /// Pays for the bytes before it makes them.
    pub fn get(&mut self, index: u32, entity: u64, budget: &mut Budget) -> Result<Vec<u8>, Error> {
        let mut bytes = |value: &[f64]| -> Result<Vec<u8>, Error> {
            budget.pay(value.len().saturating_mul(8))?;
            Ok(value.iter().flat_map(|v| v.to_le_bytes()).collect())
        };
        match self.part(index, false)? {
            (Access::Component(name), world) => {
                let table = world.part::<Table>(name);
                let entity = Entity::from_bits(entity);
                match table.rows.get(&entity) {
                    Some(value) => bytes(value),
                    None => Err(Error::NoComponent(name.clone(), entity.to_string())),
                }
            }
            (Access::Resource(name), world) => bytes(&world.part::<Values>(name).0),
        }
    }

    pub fn put(&mut self, index: u32, entity: u64, value: Vec<f64>) -> Result<(), Error> {
        if value.iter().any(|v| v.is_nan()) {
            return Err(Error::NotANumber);
        }
        if value.iter().any(|v| v.is_infinite()) {
            return Err(Error::Crashed("a snapshot can't hold an infinity".into()));
        }
        match self.part(index, true)? {
            (Access::Component(name), world) => {
                let entity = Entity::from_bits(entity);
                if !world.contains(entity) {
                    return Err(Error::NoEntity(entity.to_string()));
                }
                world.part_mut::<Table>(name).rows.insert(entity, value);
            }
            (Access::Resource(name), world) => world.part_mut::<Values>(name).0 = value,
        }
        Ok(())
    }

    pub fn remove(&mut self, index: u32, entity: u64) -> Result<(), Error> {
        let (name, world) = self.component(index, true)?;
        world
            .part_mut::<Table>(&name)
            .rows
            .remove(&Entity::from_bits(entity));
        Ok(())
    }

    /// Each entity costs an item, so a call can't grow the world without end.
    pub fn spawn(&mut self, budget: &mut Budget) -> Result<u64, Error> {
        let world = &mut self.world;
        budget.pay(0)?;
        Ok(world.spawn().to_bits())
    }

    pub fn despawn(&mut self, entity: u64) -> Result<bool, Error> {
        let world = &mut self.world;
        Ok(world.despawn(Entity::from_bits(entity)))
    }

    pub fn players(&self) -> Result<u32, Error> {
        u32::try_from(self.actions.len()).map_err(|_| Error::Crashed("too many players".into()))
    }

    pub fn action(&self, player: u32, name: &str) -> Result<f64, Error> {
        let found = usize::try_from(player)
            .ok()
            .and_then(|p| self.actions.get(p));
        let Some(actions) = found else {
            return Err(Error::Crashed(format!("there is no player {player}")));
        };
        Ok(actions.get(name).copied().unwrap_or(0.0))
    }

    /// For each entity that a player controls, 8 bytes of the entity and 4 of the player, by the
    /// entity's number as a script has it, the lowest first. Not by the order of [`Entity`], which
    /// goes by index before generation: a script searches the list by its number. Pays for the
    /// bytes before it makes them, as [`Tick::entities`] does. An entity that the world no longer
    /// has, such as one that a system despawned earlier in the tick, is left out.
    pub fn controlled(&mut self, budget: &mut Budget) -> Result<Vec<u8>, Error> {
        let world = &self.world;
        let mut pairs: Vec<(u64, u32)> = (self.controlled.iter())
            .filter(|(entity, _)| world.contains(**entity))
            .map(|(entity, player)| (entity.to_bits(), *player))
            .collect();
        budget.pay(pairs.len().saturating_mul(12))?;
        pairs.sort_unstable();
        let pair = |(entity, player): (u64, u32)| {
            let mut bytes = entity.to_le_bytes().to_vec();
            bytes.extend(player.to_le_bytes());
            bytes
        };
        Ok(pairs.into_iter().flat_map(pair).collect())
    }
}

impl Tick {
    /// Pays for the answer before the script gets it, as [`Tick::get`] does.
    pub fn ask(
        &mut self,
        ask: Ask,
        entity: u64,
        other: u64,
        numbers: &[f64],
        budget: &mut Budget,
    ) -> Result<Vec<u8>, Error> {
        let world = &self.world;
        if numbers.iter().any(|v| v.is_nan()) {
            return Err(Error::NotANumber);
        }
        if numbers.iter().any(|v| v.is_infinite()) {
            return Err(Error::Query("a number is infinite".into()));
        }
        let space = self
            .space
            .ok_or_else(|| Error::Query("the game has no bodies".into()))?;
        let answer = space(
            world,
            ask,
            Entity::from_bits(entity),
            Entity::from_bits(other),
            numbers,
        )?;
        budget.pay(answer.len())?;
        Ok(answer)
    }
}

impl Tick {
    /// Pays for the answer before the script gets it, as [`Tick::ask`] does.
    pub fn gameplay(
        &mut self,
        what: Gameplay,
        entity: u64,
        name: &str,
        budget: &mut Budget,
    ) -> Result<Vec<u8>, Error> {
        let world = &mut self.world;
        let play = self
            .play
            .ok_or_else(|| Error::Gameplay("the game has no attributes, tags or effects".into()))?;
        let answer = play(world, what, Entity::from_bits(entity), name)?;
        budget.pay(answer.len())?;
        Ok(answer)
    }
}

/// Reads the numbers that a script handed over.
pub fn numbers(bytes: &[u8]) -> Result<Vec<f64>, Error> {
    let (each, rest) = bytes.as_chunks::<8>();
    if !rest.is_empty() {
        return Err(Error::Crashed("it gave a part of a number".into()));
    }
    Ok(each.iter().map(|b| f64::from_le_bytes(*b)).collect())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use kepler_ecs::World;
    use kepler_math::Pcg32;
    use kepler_sdk::abi::Entry;

    use super::{Access, Table, Tick, Values};
    use crate::{
        Error, ITEM_COST, MAX_BYTES, Script, SystemHost,
        call::{Budget, Call},
    };

    fn tick(world: World, parts: Vec<(Access, bool)>) -> Tick {
        Tick {
            parts,
            actions: vec![],
            controlled: BTreeMap::new(),
            world,
            space: None,
            play: None,
        }
    }

    #[test]
    fn each_spawn_costs_an_item() {
        let mut tick = tick(World::new(), vec![]);
        let mut budget = Budget::default();
        let spawned = MAX_BYTES / ITEM_COST;
        for _ in 0..spawned {
            tick.spawn(&mut budget).unwrap();
        }
        assert!(matches!(tick.spawn(&mut budget), Err(Error::TooMuch)));
        let world = tick.world;
        assert_eq!(world.entity_count(), spawned);
    }

    #[test]
    fn reads_pay_before_they_copy() {
        let mut world = World::new();
        world.add_part("big", Table::default());
        world.add_part("wide", Values(vec![0.0; MAX_BYTES / 8]));
        let entity = world.spawn();
        world
            .part_mut::<Table>("big")
            .insert(entity, vec![0.0; MAX_BYTES / 8]);
        let parts = vec![
            (Access::Component("big".into()), false),
            (Access::Resource("wide".into()), false),
        ];
        let mut tick = tick(world, parts);
        let bits = entity.to_bits();
        let mut budget = Budget::default();
        assert!(matches!(
            tick.get(0, bits, &mut budget),
            Err(Error::TooMuch)
        ));
        assert!(matches!(tick.get(1, 0, &mut budget), Err(Error::TooMuch)));
        // One row: 8 bytes and the item.
        assert_eq!(tick.entities(0, &mut budget).unwrap().len(), 8);
        budget.pay(MAX_BYTES - 2 * ITEM_COST - 8).unwrap();
        assert!(matches!(tick.entities(0, &mut budget), Err(Error::TooMuch)));
    }

    #[test]
    fn the_controlled_entities_pay_before_they_copy() {
        let mut world = World::new();
        let spawned: Vec<_> = (0..5).map(|_| world.spawn()).collect();
        assert!(world.despawn(spawned[2]));
        assert!(world.despawn(spawned[0]));
        // Index 0 of a later generation comes first as an `Entity`, last by its number.
        let again = world.spawn();
        assert_eq!(again.to_bits() as u32, 0);
        assert!(again.to_bits() > spawned[4].to_bits());
        let [mine, theirs] = [spawned[4], spawned[3]];
        let mut tick = tick(world, vec![]);
        // The despawned one is left out.
        let gone = spawned[2];
        tick.controlled = BTreeMap::from([(mine, 0), (theirs, 2), (again, 5), (gone, 7)]);
        let mut budget = Budget::default();
        let bytes = tick.controlled(&mut budget).unwrap();
        let pair = |entity: kepler_ecs::Entity, player: u32| {
            let mut bytes = entity.to_bits().to_le_bytes().to_vec();
            bytes.extend(player.to_le_bytes());
            bytes
        };
        let expected = [pair(theirs, 2), pair(mine, 0), pair(again, 5)].concat();
        assert_eq!(bytes, expected);
        // One byte short of 12 for each of the three.
        let mut budget = Budget::default();
        budget.pay(MAX_BYTES - 2 * ITEM_COST - 35).unwrap();
        assert!(matches!(tick.controlled(&mut budget), Err(Error::TooMuch)));
    }

    /// Spawns one entity more than the budget allows.
    struct Spawner;
    impl kepler_sdk::System for Spawner {
        fn run(tick: &mut kepler_sdk::Tick) {
            tick.random();
            for _ in 0..=MAX_BYTES / ITEM_COST {
                tick.spawn();
            }
        }
    }

    struct Host(Pcg32);
    impl SystemHost for Host {
        fn actions(&self) -> Vec<BTreeMap<String, f64>> {
            vec![]
        }
        fn random(&mut self) -> &mut Pcg32 {
            &mut self.0
        }
    }

    #[test]
    fn a_system_that_spawns_too_much_fails_and_changes_nothing() {
        const SCRIPT: kepler_sdk::Script = kepler_sdk::Script {
            entries: &[Entry::system::<Spawner>("Spawner")],
        };
        let mut script = Script::native(SCRIPT).unwrap();
        let mut world = World::new();
        world.spawn();
        let before = world.hash().unwrap();
        let mut host = Host(Pcg32::new(1, 2));
        let random = host.0.clone();
        let failure = script.run_system("Spawner", &mut world, &mut host);
        let failure = failure.unwrap_err().to_string();
        assert!(failure.starts_with("Spawner: "), "{failure}");
        assert_eq!(world.hash().unwrap(), before);
        assert_eq!(world.entity_count(), 1);
        assert!(host.0 == random);
    }

    /// Writes a value of exactly [`MAX_BYTES`] bytes, which with its item is too much.
    struct Writer;
    impl kepler_sdk::System for Writer {
        const WRITES: &'static [kepler_sdk::Access] = &[kepler_sdk::resource("wide")];
        fn run(tick: &mut kepler_sdk::Tick) {
            tick.set_resource("wide", &[1.0; MAX_BYTES / 8]);
        }
    }

    #[test]
    fn a_write_pays_eight_bytes_for_each_number() {
        const SCRIPT: kepler_sdk::Script = kepler_sdk::Script {
            entries: &[Entry::system::<Writer>("Writer")],
        };
        let mut script = Script::native(SCRIPT).unwrap();
        let mut world = World::new();
        world.add_part("wide", Values(vec![]));
        let before = world.hash().unwrap();
        let mut host = Host(Pcg32::new(1, 2));
        let failure = script.run_system("Writer", &mut world, &mut host);
        let failure = failure.unwrap_err().to_string();
        assert!(failure.starts_with("Writer: "), "{failure}");
        assert_eq!(world.hash().unwrap(), before);
        assert!(world.part::<Values>("wide").0.is_empty());
    }

    /// Uses each call of a system's tick once.
    struct Everything;
    impl kepler_sdk::System for Everything {
        const READS: &'static [kepler_sdk::Access] =
            &[kepler_sdk::component("speed"), kepler_sdk::resource("step")];
        const WRITES: &'static [kepler_sdk::Access] = &[
            kepler_sdk::component("position"),
            kepler_sdk::resource("count"),
        ];
        fn run(tick: &mut kepler_sdk::Tick) {
            assert!(tick.query(&[]).is_empty());
            let step = tick.resource("step")[0];
            for entity in tick.query(&["position", "speed"]) {
                let position = tick.get("position", entity).unwrap()[0];
                let speed = tick.get("speed", entity).unwrap()[0];
                tick.set("position", entity, &[position + speed * step]);
            }
            // Those without a speed lose their position.
            for entity in tick.entities("position") {
                if tick.get("speed", entity).is_none() {
                    tick.remove("position", entity);
                }
            }
            let players = f64::from(tick.players());
            let jump = tick.action(0, "jump") + tick.action(0, "unknown");
            let roll = f64::from(tick.random_int(5, 6));
            tick.set_resource("count", &[players, jump, roll]);
            let new = tick.spawn();
            tick.set("position", new, &[7.0]);
            assert!(tick.despawn(new));
            assert!(!tick.despawn(new));
        }
    }

    fn native<T: kepler_sdk::System>() -> Script {
        let script = kepler_sdk::Script {
            entries: const { &[Entry::system::<T>("S")] },
        };
        Script::native(script).unwrap()
    }

    struct Players(Pcg32, Vec<BTreeMap<String, f64>>);
    impl SystemHost for Players {
        fn actions(&self) -> Vec<BTreeMap<String, f64>> {
            self.1.clone()
        }
        fn random(&mut self) -> &mut Pcg32 {
            &mut self.0
        }
    }

    #[test]
    fn a_system_reads_and_writes_what_it_declares() {
        let mut world = World::new();
        world.add_part("position", Table::default());
        world.add_part("speed", Table::default());
        world.add_part("step", Values(vec![0.5]));
        world.add_part("count", Values(vec![]));
        let moving = world.spawn();
        let still = world.spawn();
        world
            .part_mut::<Table>("position")
            .insert(moving, vec![1.0]);
        world.part_mut::<Table>("speed").insert(moving, vec![4.0]);
        world.part_mut::<Table>("position").insert(still, vec![2.0]);
        let jump = BTreeMap::from([("jump".to_owned(), 1.0)]);
        let mut host = Players(Pcg32::new(1, 2), vec![jump, BTreeMap::new()]);
        let mut script = native::<Everything>();
        assert!(script.system("S").is_some());
        assert!(script.task("S").is_none() && script.calculation("S").is_none());
        let result = script.run_system("S", &mut world, &mut host);
        if let Err(failure) = result {
            panic!("{failure}");
        }
        let position = world.part::<Table>("position");
        assert_eq!(position.get(moving), Some(&[3.0][..]));
        assert_eq!(position.get(still), None);
        assert_eq!(world.part::<Values>("count").0, vec![2.0, 1.0, 5.0]);
        assert_eq!(world.entity_count(), 2);
    }

    /// A system that fails in `run` with a world of a component `position` with one entity, and a
    /// resource `count`.
    macro_rules! failing {
        ($name:ident, $reads:expr, $writes:expr, |$tick:ident, $entity:ident| $body:expr) => {
            struct $name;
            impl kepler_sdk::System for $name {
                const READS: &'static [kepler_sdk::Access] = $reads;
                const WRITES: &'static [kepler_sdk::Access] = $writes;
                fn run($tick: &mut kepler_sdk::Tick) {
                    let $entity = $tick.entities("position")[0];
                    $body;
                }
            }
        };
    }

    const POSITION: &[kepler_sdk::Access] = &[kepler_sdk::component("position")];
    const BOTH: &[kepler_sdk::Access] = &[
        kepler_sdk::component("position"),
        kepler_sdk::resource("count"),
    ];

    failing!(WritesARead, POSITION, &[], |tick, entity| tick.set(
        "position",
        entity,
        &[1.0]
    ));
    failing!(UsesAnother, POSITION, &[], |tick, entity| {
        let _ = tick.get("speed", entity);
    });
    failing!(WritesANan, &[], BOTH, |tick, entity| tick.set(
        "position",
        entity,
        &[f64::NAN]
    ));
    failing!(WritesAnInfinity, &[], BOTH, |tick, _entity| tick
        .set_resource("count", &[f64::INFINITY]));
    failing!(WritesTheDead, &[], BOTH, |tick, entity| {
        tick.despawn(entity);
        tick.set("position", entity, &[1.0]);
    });
    failing!(ResourceAsWrite, BOTH, &[], |tick, _entity| tick
        .set_resource("count", &[1.0]));

    failing!(OtherKind, POSITION, &[], |tick, _entity| {
        let _ = tick.resource("position");
    });

    /// Runs `S` of `script` over the world, which must stay as it was. Gives the error.
    fn failure(script: &mut Script, world: &mut World) -> String {
        let before = world.hash().unwrap();
        let mut host = Players(Pcg32::new(1, 2), vec![]);
        let failure = script.run_system("S", world, &mut host).unwrap_err();
        assert_eq!(world.hash().unwrap(), before);
        assert_eq!(failure.name, "S");
        failure.to_string()
    }

    fn small_world() -> World {
        let mut world = World::new();
        world.add_part("position", Table::default());
        world.add_part("count", Values(vec![]));
        let entity = world.spawn();
        world
            .part_mut::<Table>("position")
            .insert(entity, vec![0.0]);
        world
    }

    #[test]
    fn a_system_that_breaks_a_rule_fails_and_changes_nothing() {
        let cases = [
            (native::<WritesARead>(), "which it declares only in `READS`"),
            (native::<UsesAnother>(), "`speed`, which it doesn't declare"),
            (native::<WritesANan>(), "NaN"),
            (native::<WritesAnInfinity>(), "infinity"),
            (native::<WritesTheDead>(), "isn't alive"),
            (
                native::<ResourceAsWrite>(),
                "which it declares only in `READS`",
            ),
            (
                native::<OtherKind>(),
                "`position`, which it doesn't declare",
            ),
        ];
        for (mut script, why) in cases {
            let failure = failure(&mut script, &mut small_world());
            assert!(failure.contains(why), "{failure}");
        }
    }

    #[test]
    fn a_system_needs_each_part_that_it_declares_and_of_its_kind() {
        let mut world = World::new();
        world.add_part("position", Values(vec![]));
        let failure = failure(&mut native::<WritesARead>(), &mut world);
        assert!(failure.contains("no part `position`"), "{failure}");
        let mut script = native::<WritesARead>();
        let mut host = Players(Pcg32::new(1, 2), vec![]);
        let failure = script.run_system("T", &mut world, &mut host).unwrap_err();
        assert_eq!(failure.name, "T");
    }

    #[test]
    fn the_engine_checks_each_access_also_without_the_sdk() {
        let mut world = World::new();
        world.add_part("position", Table::default());
        world.add_part("count", Values(vec![2.0]));
        let entity = world.spawn();
        let bits = entity.to_bits();
        let parts = vec![
            (Access::Component("position".into()), true),
            (Access::Resource("count".into()), false),
        ];
        let mut tick = tick(world, parts);
        tick.actions = vec![BTreeMap::new()];
        let mut budget = Budget::default();
        fn crashed<T>(result: Result<T, Error>, why: &str) {
            match result {
                Err(Error::Crashed(text)) => assert!(text.contains(why), "{text}"),
                _ => panic!("no crash for {why}"),
            }
        }
        crashed(tick.has(5, bits), "didn't declare part 5");
        crashed(tick.has(1, bits), "is a resource");
        crashed(tick.action(1, "jump"), "no player 1");
        assert_eq!(tick.action(0, "jump").unwrap(), 0.0);
        assert_eq!(tick.players().unwrap(), 1);
        assert!(matches!(
            tick.get(0, bits, &mut budget),
            Err(Error::NoComponent(..))
        ));
        assert!(!tick.has(0, bits).unwrap());
        tick.put(0, bits, vec![1.0]).unwrap();
        assert!(tick.has(0, bits).unwrap());
        assert_eq!(tick.get(1, 0, &mut budget).unwrap(), 2.0_f64.to_le_bytes());
        tick.remove(0, bits).unwrap();
        assert!(!tick.has(0, bits).unwrap());
        assert!(matches!(tick.remove(1, 0), Err(Error::ReadOnly(_))));
        assert!(tick.despawn(bits).unwrap());

        crashed(super::tick(&mut None).map(|_| ()), "only a system");
        crashed(super::numbers(&[0; 9]), "a part of a number");
        assert_eq!(super::numbers(&1.5_f64.to_le_bytes()).unwrap(), vec![1.5]);
    }

    /// Each calculation and task moves its call around a few times, and has no tick. A tick held
    /// in the call made each of them slower.
    #[test]
    fn a_call_without_a_system_moves_few_bytes() {
        let size = size_of::<Call>();
        assert!(size <= 320, "a call takes {size} bytes");
    }

    #[test]
    fn a_question_is_checked_and_its_answer_paid_for() {
        use kepler_sdk::abi::Ask;
        fn answer(
            _: &World,
            ask: Ask,
            entity: kepler_ecs::Entity,
            _: kepler_ecs::Entity,
            n: &[f64],
        ) -> Result<Vec<u8>, Error> {
            match ask {
                Ask::Velocity => Err(Error::NoBody(entity.to_string())),
                _ => Ok(vec![0; n.len()]),
            }
        }
        let mut budget = Budget::default();
        let mut tick = tick(World::new(), vec![]);
        let asked = tick.ask(Ask::Ray, 0, 0, &[1.0], &mut budget);
        assert!(matches!(asked, Err(Error::Query(why)) if why.contains("no bodies")));
        tick.space = Some(answer);
        assert!(matches!(
            tick.ask(Ask::Ray, 0, 0, &[f64::NAN], &mut budget),
            Err(Error::NotANumber)
        ));
        assert!(matches!(
            tick.ask(Ask::Ray, 0, 0, &[f64::INFINITY], &mut budget),
            Err(Error::Query(_))
        ));
        assert!(matches!(
            tick.ask(Ask::Velocity, 0, 0, &[], &mut budget),
            Err(Error::NoBody(_))
        ));
        assert_eq!(
            tick.ask(Ask::Ray, 0, 0, &[1.0; 3], &mut budget)
                .unwrap()
                .len(),
            3
        );
        budget.pay(MAX_BYTES - 2 * ITEM_COST - 3 - 2).unwrap();
        assert!(matches!(
            tick.ask(Ask::Ray, 0, 0, &[1.0; 3], &mut budget),
            Err(Error::TooMuch)
        ));
    }

    #[test]
    fn gameplay_reaches_the_game_and_its_answer_is_paid_for() {
        use kepler_sdk::abi::Gameplay;
        fn play(
            world: &mut World,
            what: Gameplay,
            entity: kepler_ecs::Entity,
            name: &str,
        ) -> Result<Vec<u8>, Error> {
            match what {
                Gameplay::Apply => Err(Error::NoEffect(name.into())),
                Gameplay::Grant => {
                    world.spawn();
                    Ok(vec![1])
                }
                _ => Ok(vec![u8::try_from(entity.to_bits()).unwrap(); name.len()]),
            }
        }
        let mut budget = Budget::default();
        let mut tick = tick(World::new(), vec![]);
        let played = tick.gameplay(Gameplay::Tag, 0, "A", &mut budget);
        assert!(matches!(played, Err(Error::Gameplay(why)) if why.contains("no attributes")));
        tick.play = Some(play);
        assert!(matches!(
            tick.gameplay(Gameplay::Apply, 0, "Burn", &mut budget),
            Err(Error::NoEffect(name)) if name == "Burn"
        ));
        assert_eq!(
            tick.gameplay(Gameplay::Attribute, 4, "abc", &mut budget)
                .unwrap(),
            [4, 4, 4]
        );
        // It changes the world of the call.
        assert_eq!(
            tick.gameplay(Gameplay::Grant, 0, "", &mut budget).unwrap(),
            [1]
        );
        assert_eq!(tick.world.entity_count(), 1);
        budget.pay(MAX_BYTES - 3 * ITEM_COST - 4 - 2).unwrap();
        assert!(matches!(
            tick.gameplay(Gameplay::Attribute, 4, "abc", &mut budget),
            Err(Error::TooMuch)
        ));
    }

    #[test]
    fn tables_and_values_survive_a_snapshot() {
        let world = small_world();
        world.part_mut::<Values>("count").0 = vec![3.0];
        let saved = world.save().unwrap();
        let mut other = small_world();
        other.spawn();
        other.load(&saved).unwrap();
        assert_eq!(other.hash().unwrap(), world.hash().unwrap());
        assert_eq!(other.part::<Values>("count").0, vec![3.0]);
    }
}
