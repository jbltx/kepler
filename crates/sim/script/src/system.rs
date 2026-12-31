//! The parts of the world that a system of a script uses, and the checks of each access.

use std::collections::BTreeMap;

use kepler_ecs::{
    Entity, Part, World,
    codec::{CodecError, Reader, Writer},
};

use crate::{Error, call::Budget};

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
#[derive(Default)]
pub struct Tick {
    /// Those that it reads first, then those that it writes.
    pub parts: Vec<(Access, bool)>,
    pub actions: Vec<BTreeMap<String, f64>>,
    /// The game's world, for the time of the call.
    pub world: Option<World>,
}

fn no_world() -> Error {
    Error::Crashed("only a system can use the world".into())
}

impl Tick {
    fn part(&mut self, index: u32, write: bool) -> Result<(&Access, &mut World), Error> {
        let world = self.world.as_mut().ok_or_else(no_world)?;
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
        let world = self.world.as_mut().ok_or_else(no_world)?;
        budget.pay(0)?;
        Ok(world.spawn().to_bits())
    }

    pub fn despawn(&mut self, entity: u64) -> Result<bool, Error> {
        let world = self.world.as_mut().ok_or_else(no_world)?;
        Ok(world.despawn(Entity::from_bits(entity)))
    }

    pub fn players(&self) -> Result<u32, Error> {
        self.world.as_ref().ok_or_else(no_world)?;
        u32::try_from(self.actions.len()).map_err(|_| Error::Crashed("too many players".into()))
    }

    pub fn action(&self, player: u32, name: &str) -> Result<f64, Error> {
        self.world.as_ref().ok_or_else(no_world)?;
        let found = usize::try_from(player)
            .ok()
            .and_then(|p| self.actions.get(p));
        let Some(actions) = found else {
            return Err(Error::Crashed(format!("there is no player {player}")));
        };
        Ok(actions.get(name).copied().unwrap_or(0.0))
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
    use crate::{Error, ITEM_COST, MAX_BYTES, Script, SystemHost, call::Budget};

    fn tick(world: World, parts: Vec<(Access, bool)>) -> Tick {
        Tick {
            parts,
            actions: vec![],
            world: Some(world),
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
        let world = tick.world.unwrap();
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
}
