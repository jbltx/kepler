use alloc::vec::Vec;

use crate::{
    abi::{Ask, Declare, Gameplay, Host, Reason},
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

/// One instance of an effect on one entity, as one number: what [`Tick::apply_effect`] gives. It is
/// never 0.
///
/// Within the entity's history, a new instance never gets the number of an earlier one. Two
/// applications that stack, merge or refresh into one instance share its handle. A restored save
/// takes the entity back to the handles of the save, so a number kept from before the restore can
/// name another instance later: keep handles in the world, where a save keeps them too.
pub type EffectHandle = u64;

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

    /// Each entity that a player controls, with that player, from 0 in the order the players
    /// joined, the lowest entity first. The engine decides it by the rule of its input: a role's
    /// `controls` and who holds which seat of it, or a placement's `playerIndex` where no role
    /// `controls` anything. Where several players have the same entity, the first of them. It
    /// follows the seats as they change, also after a rollback or a restore.
    #[must_use]
    pub fn controlled(&self) -> Vec<(Entity, u32)> {
        self.host.controlled()
    }

    /// The player who controls an entity, as [`Tick::controlled`] says, or `None` if nobody does.
    #[must_use]
    pub fn player_of(&self, entity: Entity) -> Option<u32> {
        let all = self.host.controlled();
        let found = all.binary_search_by_key(&entity, |(e, _)| *e);
        found.ok().map(|at| all[at].1)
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

/// Where a body is, and how it is turned.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: [f64; 3],
    /// A quaternion: `[x, y, z, w]`.
    pub rotation: [f64; 4],
}

/// Where a ray meets a body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub entity: Entity,
    /// From the start of the ray, in metres.
    pub distance: f64,
    pub point: [f64; 3],
    /// Out of the surface, of length one.
    pub normal: [f64; 3],
}

/// The bodies that physics moves, and what is where. A system needs to declare nothing for these,
/// also to move a body: the engine holds the bodies. Asking about an entity without a body is an
/// error.
impl Tick<'_> {
    fn ask(&self, ask: Ask, entity: Entity, other: Entity, numbers: &[f64]) -> Vec<f64> {
        let bytes = self.host.ask(ask, entity, other, numbers);
        let (each, _) = bytes.as_chunks::<8>();
        each.iter().map(|b| f64::from_le_bytes(*b)).collect()
    }

    fn entities_of(&self, ask: Ask, numbers: &[f64]) -> Vec<Entity> {
        let bytes = self.host.ask(ask, 0, 0, numbers);
        let (each, _) = bytes.as_chunks::<8>();
        each.iter().map(|b| u64::from_le_bytes(*b)).collect()
    }

    /// Where the body of an entity is.
    #[must_use]
    pub fn pose(&self, entity: Entity) -> Pose {
        let n = self.ask(Ask::Transform, entity, 0, &[]);
        Pose {
            position: [n[0], n[1], n[2]],
            rotation: [n[3], n[4], n[5], n[6]],
        }
    }

    /// How fast the body of an entity moves, in metres per second.
    #[must_use]
    pub fn velocity(&self, entity: Entity) -> [f64; 3] {
        let n = self.ask(Ask::Velocity, entity, 0, &[]);
        [n[0], n[1], n[2]]
    }

    /// The entities whose bodies touch a sphere, the lowest first.
    #[must_use]
    pub fn overlap_sphere(&self, centre: [f64; 3], radius: f64) -> Vec<Entity> {
        let [x, y, z] = centre;
        self.entities_of(Ask::OverlapSphere, &[x, y, z, radius])
    }

    /// The entities whose bodies touch a box, the lowest first. `rotation` is `[x, y, z, w]`.
    #[must_use]
    pub fn overlap_box(&self, centre: [f64; 3], half: [f64; 3], rotation: [f64; 4]) -> Vec<Entity> {
        let ([x, y, z], [a, b, c], [qx, qy, qz, qw]) = (centre, half, rotation);
        self.entities_of(Ask::OverlapBox, &[x, y, z, a, b, c, qx, qy, qz, qw])
    }

    /// The entities whose bodies have their centre in a cone, the lowest first. It starts at
    /// `apex`, points along `direction` for `length` metres, and opens by `half_angle` radians
    /// to each side.
    #[must_use]
    pub fn overlap_cone(
        &self,
        apex: [f64; 3],
        direction: [f64; 3],
        length: f64,
        half_angle: f64,
    ) -> Vec<Entity> {
        let ([x, y, z], [a, b, c]) = (apex, direction);
        self.entities_of(Ask::OverlapCone, &[x, y, z, a, b, c, length, half_angle])
    }

    /// The bodies on the way from `from` to `from + motion`, nearest first.
    #[must_use]
    pub fn cast_ray(&self, from: [f64; 3], motion: [f64; 3]) -> Vec<Hit> {
        let ([x, y, z], [a, b, c]) = (from, motion);
        let bytes = self.host.ask(Ask::Ray, 0, 0, &[x, y, z, a, b, c]);
        let (each, _) = bytes.as_chunks::<64>();
        let hit = |b: &[u8; 64]| {
            let (words, _) = b.as_chunks::<8>();
            let n = |i: usize| f64::from_le_bytes(words[i]);
            Hit {
                entity: u64::from_le_bytes(words[0]),
                distance: n(1),
                point: [n(2), n(3), n(4)],
                normal: [n(5), n(6), n(7)],
            }
        };
        each.iter().map(hit).collect()
    }

    /// Moves the body of an entity there at once. It keeps its velocity, and joints pull it back on
    /// the next step. `rotation` needs length one.
    pub fn set_pose(&mut self, entity: Entity, pose: Pose) {
        let ([x, y, z], [qx, qy, qz, qw]) = (pose.position, pose.rotation);
        self.host
            .ask(Ask::SetTransform, entity, 0, &[x, y, z, qx, qy, qz, qw]);
    }

    /// Sets how fast the body of an entity moves, in metres per second, up to 500. Only a dynamic
    /// body moves.
    pub fn set_velocity(&mut self, entity: Entity, velocity: [f64; 3]) {
        self.host.ask(Ask::SetVelocity, entity, 0, &velocity);
    }

    /// Sets how fast the body of an entity spins, in radians per second about each axis, up to 47.
    /// Its linear velocity stays: `[0.0; 3]` with [`Tick::set_velocity`] makes it start still.
    /// Only a dynamic body spins.
    pub fn set_angular_velocity(&mut self, entity: Entity, spin: [f64; 3]) {
        self.host.ask(Ask::SetAngularVelocity, entity, 0, &spin);
    }

    /// Whether a ray from the centre of the body of `from` meets the body of `to` before any other.
    #[must_use]
    pub fn sees(&self, from: Entity, to: Entity) -> bool {
        self.host.ask(Ask::Sight, from, to, &[]) == [1]
    }
}

/// Attributes, tags, effects and abilities (UGAS). A system needs to declare nothing for these: it goes through
/// the UGAS runtime, as a region does, and never writes UGAS parts itself. A name that the game
/// lacks, or an entity without a controller, is an error.
impl Tick<'_> {
    fn number_of(&self, what: Gameplay, entity: Entity, name: &str) -> f64 {
        let bytes = self.host.gameplay(what, entity, name);
        let (each, _) = bytes.as_chunks::<8>();
        each.first().map_or(0.0, |b| f64::from_le_bytes(*b))
    }

    fn count_of(&self, what: Gameplay, entity: Entity, name: &str) -> u64 {
        let bytes = self.host.gameplay(what, entity, name);
        let (each, _) = bytes.as_chunks::<8>();
        each.first().map_or(0, |b| u64::from_le_bytes(*b))
    }

    /// The Current Value of an attribute: the Base Value with all active effects, clamped.
    #[must_use]
    pub fn attribute(&self, entity: Entity, name: &str) -> f64 {
        self.number_of(Gameplay::Attribute, entity, name)
    }

    /// Whether an entity has an attribute, from an attribute set of its controller. Unlike
    /// [`Tick::attribute`], one that it lacks is no error: a system can leave such an entity alone.
    #[must_use]
    pub fn has_attribute(&self, entity: Entity, name: &str) -> bool {
        self.host.gameplay(Gameplay::HasAttribute, entity, name) == [1]
    }

    /// The Base Value of an attribute.
    #[must_use]
    pub fn base_attribute(&self, entity: Entity, name: &str) -> f64 {
        self.number_of(Gameplay::BaseAttribute, entity, name)
    }

    /// How often an entity has a tag or one below it, such as `State.Debuff` for
    /// `State.Debuff.Stunned`.
    #[must_use]
    pub fn tag_count(&self, entity: Entity, tag: &str) -> u64 {
        self.count_of(Gameplay::Tag, entity, tag)
    }

    /// Whether an entity has a tag or one below it.
    #[must_use]
    pub fn has_tag(&self, entity: Entity, tag: &str) -> bool {
        self.tag_count(entity, tag) > 0
    }

    /// Applies an effect of the game by its name, at level 1, and gives the handle of its instance,
    /// for [`Tick::remove_effect_by_handle`]. `None` if a rule of the effect refused it, such as a
    /// tag that blocks it. An effect that stacks, merges or refreshes gives the handle of the
    /// instance that it joined.
    pub fn apply_effect(&mut self, entity: Entity, effect: &str) -> Option<EffectHandle> {
        let handle = self.count_of(Gameplay::Apply, entity, effect);
        (handle != 0).then_some(handle)
    }

    /// Removes every instance of an effect from an entity, and says how many went.
    pub fn remove_effect(&mut self, entity: Entity, effect: &str) -> u64 {
        self.count_of(Gameplay::Remove, entity, effect)
    }

    /// Removes the one instance of an effect that [`Tick::apply_effect`] gave this handle, and
    /// leaves the others. A handle that the entity has no longer, because its instance ended or
    /// went, is an error.
    pub fn remove_effect_by_handle(&mut self, entity: Entity, handle: EffectHandle) {
        let digits = alloc::format!("{handle}");
        self.host.gameplay(Gameplay::RemoveHandle, entity, &digits);
    }

    /// Grants a tag until [`Tick::revoke_tag`]. The tag is one that an effect of the game grants.
    /// `false` if UGAS refused it.
    pub fn grant_tag(&mut self, entity: Entity, tag: &str) -> bool {
        self.host.gameplay(Gameplay::Grant, entity, tag) == [1]
    }

    /// Takes back the earliest [`Tick::grant_tag`] of a tag. `false` if there was none.
    pub fn revoke_tag(&mut self, entity: Entity, tag: &str) -> bool {
        self.host.gameplay(Gameplay::Revoke, entity, tag) == [1]
    }

    /// Tries an ability that `entity` was granted, by its name, on `target`, as a player's input
    /// would: it pays the cost, starts the cooldown and runs up to its first wait. `true` if it
    /// started. `false` if a check of UGAS refused it, such as a cooldown, a tag, a cost it can't
    /// pay, a target out of range, or an entity without the ability. An ability that the game
    /// lacks is an error.
    pub fn try_ability(&mut self, entity: Entity, ability: &str, target: Entity) -> bool {
        let name = alloc::format!("{target} {ability}");
        self.host.gameplay(Gameplay::Activate, entity, &name) == [1]
    }
}

/// The regions of the game's scenes, which apply their effects to who is inside. An entity that
/// isn't alive is an error.
impl Tick<'_> {
    /// Takes an entity out of every region it is in, now, as if it walked out: each region takes
    /// back what it applied. Says how many regions it left. Where its anchor is still inside, it
    /// enters again at the next update of the regions, unless [`Tick::keep_out_of_regions`].
    pub fn leave_regions(&mut self, entity: Entity) -> u64 {
        self.count_of(Gameplay::LeaveRegions, entity, "")
    }

    /// With `out`, the entity is in no region from the next update of the regions on: it leaves
    /// those it is in, and enters none. Without, it takes part again. Says whether that changed
    /// anything.
    pub fn keep_out_of_regions(&mut self, entity: Entity, out: bool) -> bool {
        let what = if out {
            Gameplay::KeepOut
        } else {
            Gameplay::LetIn
        };
        self.host.gameplay(what, entity, "") == [1]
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
