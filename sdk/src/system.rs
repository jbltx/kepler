use alloc::vec::Vec;

use crate::{
    abi::{Declare, Host, Reason},
    calc::index,
};

/// A part of the world that a system uses: a component or a resource, by its name in the world.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Each entity can have one value of it.
    Component(&'static str),
    /// The world has one value of it.
    Resource(&'static str),
}

impl Access {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Component(name) | Self::Resource(name) => name,
        }
    }
}

/// A component, for [`System::READS`] and [`System::WRITES`].
#[must_use]
pub const fn component(name: &'static str) -> Access {
    Access::Component(name)
}

/// A resource, for [`System::READS`] and [`System::WRITES`].
#[must_use]
pub const fn resource(name: &'static str) -> Access {
    Access::Resource(name)
}

/// Code that runs once in each tick, in the order that the project gives, over the parts of the
/// world that it declares. The engine refuses every other part.
///
/// A value of a part is a list of numbers, such as `[x, y]` for a position. A system keeps nothing
/// between two ticks: all it keeps is in the world.
pub trait System {
    /// What it only reads.
    const READS: &'static [Access] = &[];
    /// What it reads and writes. A component here can also be added and removed.
    const WRITES: &'static [Access] = &[];

    fn run(tick: &mut Tick);
}

/// What a system can do in one tick. A system that fails changes nothing in the world.
pub struct Tick<'a> {
    host: &'a dyn Host,
    reads: &'static [Access],
    writes: &'static [Access],
}

/// An entity of the world, as one number.
pub type Entity = u64;

impl Tick<'_> {
    /// The number of the part, as the engine counts them: those of `READS` first.
    fn find(&self, access: Access, write: bool) -> u32 {
        let reads = self.reads.iter().position(|a| *a == access);
        let writes = self.writes.iter().position(|a| *a == access);
        match (reads, writes) {
            (_, Some(at)) => index(self.reads.len() + at),
            (Some(at), None) if !write => index(at),
            (Some(_), None) => self.host.fail(Reason::ReadOnly, access.name()),
            (None, None) => self.host.fail(Reason::Undeclared, access.name()),
        }
    }

    /// The entities that have a component, in the same order everywhere.
    #[must_use]
    pub fn entities(&self, component: &str) -> Vec<Entity> {
        let part = self.find(Access::Component(leak(component, self)), false);
        self.host.entities(part)
    }

    /// The entities that have all these components.
    #[must_use]
    pub fn query(&self, components: &[&str]) -> Vec<Entity> {
        let Some((first, rest)) = components.split_first() else {
            return Vec::new();
        };
        let mut found = self.entities(first);
        for name in rest {
            let part = self.find(Access::Component(leak(name, self)), false);
            found.retain(|&entity| self.host.has(part, entity));
        }
        found
    }

    /// The value of a component of an entity, if it has one.
    #[must_use]
    pub fn get(&self, component: &str, entity: Entity) -> Option<Vec<f64>> {
        let part = self.find(Access::Component(leak(component, self)), false);
        self.host
            .has(part, entity)
            .then(|| self.host.get(part, entity))
    }

    /// Adds or replaces a component of a living entity. A NaN is an error.
    pub fn set(&mut self, component: &str, entity: Entity, value: &[f64]) {
        let part = self.find(Access::Component(leak(component, self)), true);
        self.host.put(part, entity, value);
    }

    /// Removes a component. Nothing happens if the entity has none.
    pub fn remove(&mut self, component: &str, entity: Entity) {
        let part = self.find(Access::Component(leak(component, self)), true);
        self.host.remove(part, entity);
    }

    /// The value of a resource.
    #[must_use]
    pub fn resource(&self, name: &str) -> Vec<f64> {
        let part = self.find(Access::Resource(leak(name, self)), false);
        self.host.get(part, 0)
    }

    pub fn set_resource(&mut self, name: &str, value: &[f64]) {
        let part = self.find(Access::Resource(leak(name, self)), true);
        self.host.put(part, 0, value);
    }

    /// A new entity without components.
    pub fn spawn(&mut self) -> Entity {
        self.host.spawn()
    }

    /// Removes an entity with all its components, also those that the system doesn't declare.
    /// Returns `false` if it was gone already.
    pub fn despawn(&mut self, entity: Entity) -> bool {
        self.host.despawn(entity)
    }

    /// How many players send actions in this tick.
    #[must_use]
    pub fn players(&self) -> u32 {
        self.host.players()
    }

    /// The value of an action of a player in this tick, such as 1 for a pressed button. An action
    /// that the player didn't send is 0.
    #[must_use]
    pub fn action(&self, player: u32, name: &str) -> f64 {
        self.host.action(player, name)
    }

    /// The next random number in `[0, 1)`, from the world's stream for systems.
    pub fn random(&mut self) -> f64 {
        self.host.random()
    }

    /// The next random integer in `[min, max)`.
    pub fn random_int(&mut self, min: i64, max: i64) -> i32 {
        self.host.random_int(min, max)
    }
}

/// Finds the declared name that equals `name`, so that [`Access`] can hold it. A name that no part
/// has fails as undeclared.
fn leak(name: &str, tick: &Tick) -> &'static str {
    let all = tick.reads.iter().chain(tick.writes);
    match all.map(|a| a.name()).find(|n| *n == name) {
        Some(found) => found,
        None => tick.host.fail(Reason::Undeclared, name),
    }
}

pub(crate) fn describe<T: System>(name: &'static str, host: &dyn Host) {
    host.declare(Declare::System, name);
    for (list, component, resource) in [
        (T::READS, Declare::ReadsComponent, Declare::ReadsResource),
        (T::WRITES, Declare::WritesComponent, Declare::WritesResource),
    ] {
        for access in list {
            match access {
                Access::Component(name) => host.declare(component, name),
                Access::Resource(name) => host.declare(resource, name),
            }
        }
    }
}

pub(crate) fn run<T: System>(_cause: u32, host: &dyn Host) {
    T::run(&mut Tick {
        host,
        reads: T::READS,
        writes: T::WRITES,
    });
}
