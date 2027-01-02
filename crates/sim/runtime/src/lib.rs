//! Runs any project as a game, with no Rust of the game's own (decision 0012).
//!
//! A [`Runtime`] is a [`kepler_replay::Game`] and a [`kepler_rollback::Pads`] over a project that
//! `kepler-project` loaded:
//!
//! - Its world holds UGAS with the project's documents, and one entity with its controller for each
//!   placement of each scene, in the order of the scenes and their placements.
//! - Its world holds a rigid body for each body of the project, at its placement, and a region
//!   for each region of each scene. A region applies its effects through UGAS to who enters, and
//!   takes them back from who leaves.
//! - A placement starts with the components that the project's `starts` give it, before the first
//!   tick. They are components that systems of its blocks declare, which read them as any other.
//! - Each tick runs UGAS, the physics, the regions, then the systems of the project's blocks, in
//!   the order of its `tick`. A `tick` that names `ugas`, `physics` or `regions` puts that step
//!   there instead.
//! - A block system may ask where a body is, how fast it moves, what touches a sphere, a box or a
//!   cone, what a ray meets and whether one body sees another, with no part to declare. It may set
//!   where a body is and how fast it moves, in the same way.
//! - A block system may read an entity's attributes and tags, apply and remove an effect by name,
//!   remove one instance of it by the handle that applying it gave, and grant and revoke a tag that
//!   an effect of the game grants, through the UGAS runtime. It may try an ability of an entity by
//!   its name on a target, as an input would, and learn whether it started.
//! - A block system may take an entity out of every region at once, with what those regions
//!   applied, and keep it out of all regions until it lets it in again.
//! - Its input is general: for one player, the values of the project's input actions for the next
//!   tick. An action that a player doesn't send is 0 for that tick.
//! - [`Runtime::seat_entity`] is the one rule of who controls what, for input, cameras, screens and
//!   systems: the entity of a player's seat among those that their role `controls`, as
//!   [`Runtime::seat`] gave it, with the seats numbered over the roles. In a project where no role
//!   `controls` anything, the entity of the placement with that player's `playerIndex`.
//!   [`Runtime::player_of`] says it the other way round, and a block system reads that through
//!   `kepler_sdk::Tick::player_of` and `kepler_sdk::Tick::controlled`.
//! - Before UGAS ticks, a player's input actions activate the abilities granted with their
//!   `inputId` on the entity that the player controls (UGAS §11.9). An action activates them at the
//!   press of an `OnPressed` action, the release of an `OnReleased` one, and at each tick that a
//!   `WhileHeld` one is on. An action is on while its value isn't 0.
//! - [`Seats`] gives players their roles in the order they join, and says whether a player may send
//!   an input. A server's `Rules` is a closure over it.
//! - An [`Input`] is actions or a seat, so that the replay of a server's run records the seats it
//!   gave. [`Runtime::apply`] takes either.
//! - [`Runtime::session`] says how many times the world started again, and the outcome that the
//!   project's systems set, with the players it's for. A HUD shows them without knowing the game.
//!   Systems write them with `kepler_sdk::session`.
//! - [`Runtime::header`] names the project, its documents and its scripts, for a replay.
//!
//! The runtime reads no file: the caller makes each block's [`Script`] from its `code`, as wasm in
//! the sandbox or as native code. All state is in the world, as the rules of `crates/sim` ask.

mod crossing;
mod play;
mod roles;
mod scene;
mod session;
mod space;
mod starts;

pub use roles::{Seats, Taker};
pub use session::{OUTCOME, Outcome, RESETS, Session};

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::sync::Arc;

use kepler_content::{Document, Kind, Value};
use kepler_ecs::{Entity, Resource, Schedule, World};
use kepler_math::Pcg32;
use kepler_project::{Body, Motion, Project, Shape, Step as Planned};
use kepler_replay::{Game, Header};
use kepler_rollback::Pads;
use kepler_script::{Access, Script, SystemHost, Table, Values};
use kepler_ugas::InputId;
use kepler_ugas::content::Content;
use serde::{Deserialize, Serialize};
use xxhash_rust::xxh3::xxh3_64;

/// The most players of one game.
pub const MAX_PLAYERS: u32 = 16;

/// The values of the project's input actions that one player sends for the next tick.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Actions {
    /// From 0, in the order the players joined.
    pub player: u32,
    /// By the names of `InputAction` documents.
    pub values: BTreeMap<String, f64>,
}

/// One player's actions for one tick, as rollback sends them between peers.
pub type Pad = BTreeMap<String, f64>;

/// A role that a server gives a player, for [`Runtime::seat`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    /// The player, as in [`Actions::player`].
    pub seat: u32,
    /// The role's name, or `None` for no role.
    pub role: Option<String>,
}

/// What a run of a project takes, so that its replay holds it: a player's actions, or a seat that
/// the server gives. See [`Runtime::apply`].
///
/// In JSON, as players send it, it is the [`Actions`] or the [`Seat`] alone. In the binary of a
/// replay, which doesn't describe itself, it names its variant.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    Actions(Actions),
    Seat(Seat),
}

impl From<Actions> for Input {
    fn from(actions: Actions) -> Self {
        Self::Actions(actions)
    }
}

/// The form of [`Input`] in a binary encoding.
#[derive(Serialize, Deserialize)]
enum Tagged<A, S> {
    Actions(A),
    Seat(S),
}

/// The form of [`Input`] in JSON: an [`Actions`] has `player` and `values`, a [`Seat`] has `seat`.
#[derive(Deserialize)]
struct Bare {
    player: Option<u32>,
    values: Option<BTreeMap<String, f64>>,
    seat: Option<u32>,
    role: Option<String>,
}

impl Serialize for Input {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let human = serializer.is_human_readable();
        match (self, human) {
            (Self::Actions(a), true) => a.serialize(serializer),
            (Self::Seat(s), true) => s.serialize(serializer),
            (Self::Actions(a), false) => Tagged::<_, &Seat>::Actions(a).serialize(serializer),
            (Self::Seat(s), false) => Tagged::<&Actions, _>::Seat(s).serialize(serializer),
        }
    }
}

impl<'de> Deserialize<'de> for Input {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        if !deserializer.is_human_readable() {
            return Ok(match Tagged::deserialize(deserializer)? {
                Tagged::Actions(a) => Self::Actions(a),
                Tagged::Seat(s) => Self::Seat(s),
            });
        }
        match Bare::deserialize(deserializer)? {
            Bare {
                player: Some(player),
                values: Some(values),
                seat: None,
                role: None,
            } => Ok(Self::Actions(Actions { player, values })),
            Bare {
                player: None,
                values: None,
                seat: Some(seat),
                role,
            } => Ok(Self::Seat(Seat { seat, role })),
            _ => Err(serde::de::Error::custom(
                "an input has `player` and `values`, or `seat` and maybe `role`",
            )),
        }
    }
}

/// Why the runtime can't take an input or a project. Nothing changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// The project has no `InputAction` of this name.
    NoAction(String),
    /// An action's value is a NaN or an infinity.
    NotFinite(String),
    /// The player is [`MAX_PLAYERS`] or more.
    NoPlayer(u32),
    /// The project has no role of this name.
    NoRole(String),
    /// A block names systems, but the caller gave no script for it.
    NoScript(String),
    /// The script of a block lacks a system that the project's tick names.
    NoSystem { block: String, system: String },
    /// A system declares a part that the world already holds, such as one of UGAS or of the
    /// runtime, or `world`.
    Taken(String),
    /// Systems declare a part both as a component and as a resource.
    TwoKinds(String),
    /// A system declares a part of the session, such as [`OUTCOME`], as a component.
    NotAResource(String),
    /// UGAS refused the documents or a placement.
    Ugas(String),
    /// Physics can't simulate a body of the project.
    Body(String),
    /// Physics can't ask about the shape of a region of a scene.
    Region(String),
    /// A placement can't start with what the project gives it: the file, the scene, the placement
    /// and why.
    Start(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoAction(name) => write!(f, "the project has no InputAction named {name}"),
            Self::NotFinite(name) => write!(f, "the value of {name} isn't a finite number"),
            Self::NoPlayer(player) => {
                write!(f, "player {player} is too many: at most {MAX_PLAYERS} play")
            }
            Self::NoRole(name) => write!(f, "the project has no role named {name}"),
            Self::NoScript(block) => write!(f, "block {block} has systems but no script"),
            Self::NoSystem { block, system } => {
                write!(f, "the script of block {block} has no system {system}")
            }
            Self::Taken(name) => write!(f, "a system declares {name}, which the world already has"),
            Self::TwoKinds(name) => {
                write!(
                    f,
                    "systems declare {name} both as a component and as a resource"
                )
            }
            Self::NotAResource(name) => write!(f, "{name} is a resource, not a component"),
            Self::Ugas(why) => write!(f, "UGAS refused the project: {why}"),
            Self::Body(why) => write!(f, "a body can't be simulated: {why}"),
            Self::Region(why) => write!(f, "a region can't be used: {why}"),
            Self::Start(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

/// The actions of the next tick, for each player. Kept in the world, so that a snapshot taken
/// between an input and its tick holds it. It never gets shorter: a player who sent nothing for a
/// tick is still there, with no actions.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Pending(Vec<BTreeMap<String, f64>>);

impl Resource for Pending {
    const NAME: &str = "runtime.actions";
}

/// The actions that were on at the last tick, for each player, to tell a press from a hold. Only in
/// a world where a placement has a player: nobody else receives input.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct On(Vec<BTreeSet<String>>);

impl Resource for On {
    const NAME: &str = "runtime.on";
}

/// The role of each player, by [`Runtime::seat`]: `None` for one who holds none. In the world, so
/// that a snapshot and a rollback keep who controls what, and which actions each peer takes from
/// whom. Only in a world whose project has roles.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Seated(Vec<Option<String>>);

impl Resource for Seated {
    const NAME: &str = "runtime.seated";
}

/// When an action activates the abilities granted with it: its `triggerBehavior` (UGAS §11.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Trigger {
    Pressed,
    Released,
    Held,
    /// `OnTap` and `OnDoubleTap`, which the runtime doesn't time yet.
    Never,
}

impl Trigger {
    fn fires(self, was: bool, is: bool) -> bool {
        match self {
            Self::Pressed => !was && is,
            Self::Released => was && !is,
            Self::Held => is,
            Self::Never => false,
        }
    }
}

/// The stream that block systems draw from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Stream(Pcg32);

impl Resource for Stream {
    const NAME: &str = "runtime.random";
}

/// What a system sees of the game besides the world. A copy of the world's resources for the time
/// of one call.
struct Host {
    actions: Vec<BTreeMap<String, f64>>,
    random: Pcg32,
    /// Who controls each entity, as [`Runtime::player_of`] says.
    controlled: BTreeMap<Entity, u32>,
}

impl SystemHost for Host {
    fn actions(&self) -> Vec<BTreeMap<String, f64>> {
        self.actions.clone()
    }
    fn random(&mut self) -> &mut Pcg32 {
        &mut self.random
    }
    fn controlled(&self) -> BTreeMap<Entity, u32> {
        self.controlled.clone()
    }
    fn space(&self) -> Option<kepler_script::Space> {
        Some(space::answer)
    }
    fn play(&self) -> Option<kepler_script::Play> {
        Some(gameplay)
    }
}

/// The [`kepler_script::Play`] of the runtime: the scenes answer for their regions, UGAS for the
/// rest.
fn gameplay(
    world: &mut World,
    what: kepler_script::Gameplay,
    entity: Entity,
    name: &str,
) -> Result<Vec<u8>, kepler_script::Error> {
    use kepler_script::Gameplay::{KeepOut, LeaveRegions, LetIn};
    match what {
        LeaveRegions | KeepOut | LetIn => crossing::answer::<scene::Scenes>(world, what, entity),
        _ => play::answer(world, what, entity, name),
    }
}

/// A system of the tick: the index of its block's script, and its name.
#[derive(Clone, Debug)]
struct Step {
    script: usize,
    name: String,
}

/// One step of the tick.
#[derive(Clone, Copy, Debug)]
enum Phase {
    Ugas,
    Physics,
    Regions,
    /// The system of `Runtime::tick` at this index.
    System(usize),
}

/// A project that runs.
pub struct Runtime {
    name: String,
    world: World,
    scripts: Vec<Script>,
    tick: Vec<Step>,
    order: Vec<Phase>,
    /// What each region does, and to whom, in the order of the regions.
    regions: Vec<scene::Rule>,
    /// The entity of each placement instance.
    instances: BTreeMap<String, Entity>,
    /// The entity of each placement, named or not, in the order of the scenes and their placements.
    placements: Vec<Entity>,
    actions: BTreeSet<String>,
    /// How each action triggers abilities, by its name.
    triggers: BTreeMap<String, Trigger>,
    /// The entity that each player controls: the first placement with their `playerIndex`. Only
    /// when no role `controls` anything.
    controlled: BTreeMap<u32, Entity>,
    /// Whether input activates abilities: some ability is granted with an input action, and some
    /// player controls an entity. Only then does the world hold the actions of the last tick.
    triggers_abilities: bool,
    /// The entities that each role controls, in the order of the placements, by the role's name.
    roles: BTreeMap<String, Vec<Entity>>,
    /// The actions that each role may send, by its name. Empty for a project without roles.
    allowed: BTreeMap<String, BTreeSet<String>>,
    /// Whether some role `controls` an entity: then input goes by role, never by `playerIndex`.
    by_role: bool,
    /// The numbers of the seats of each role, numbered over the roles in the project's order: the
    /// first and the one after the last, `None` for a role without a limit. See
    /// [`Runtime::seat_entity`].
    numbered: BTreeMap<String, (u32, Option<u32>)>,
    content: u64,
    scripts_hash: u64,
    seed: u64,
    failures: Vec<String>,
}

impl Runtime {
    /// Builds the world of `project`. `scripts` holds a script for each block that has systems, by
    /// the block's name, with the hash of its code for the replay's header, such as the hash that
    /// `kepler-cook` stored it under.
    ///
    /// # Errors
    /// If a block lacks its script or a system, or UGAS refuses the documents.
    pub fn new(
        project: &Project,
        scripts: BTreeMap<String, (Script, u64)>,
        seed: u64,
    ) -> Result<Self, Error> {
        let mut scripts = scripts;
        let mut ordered = Vec::new();
        let mut index = BTreeMap::new();
        let mut scripts_bytes = Vec::new();
        for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
            let (script, hash) = scripts
                .remove(&block.name)
                .ok_or_else(|| Error::NoScript(block.name.clone()))?;
            index.insert(block.name.clone(), ordered.len());
            write_text(&block.name, &mut scripts_bytes);
            scripts_bytes.extend(hash.to_le_bytes());
            ordered.push(script);
        }
        let mut tick = Vec::new();
        for system in &project.tick {
            let script = index[&system.block];
            if ordered[script].system(&system.system).is_none() {
                return Err(Error::NoSystem {
                    block: system.block.clone(),
                    system: system.system.clone(),
                });
            }
            tick.push(Step {
                script,
                name: system.system.clone(),
            });
        }
        // The order of the tick changes what the systems compute, so a replay needs it too.
        for system in &project.tick {
            write_text(&system.block, &mut scripts_bytes);
            write_text(&system.system, &mut scripts_bytes);
        }
        let order: Vec<Phase> = project
            .order
            .iter()
            .map(|step| match step {
                Planned::Ugas => Phase::Ugas,
                Planned::Physics => Phase::Physics,
                Planned::Regions => Phase::Regions,
                Planned::System(i) => Phase::System(*i),
            })
            .collect();
        for phase in &order {
            match phase {
                Phase::Ugas => write_text("ugas", &mut scripts_bytes),
                Phase::Physics => write_text("physics", &mut scripts_bytes),
                Phase::Regions => write_text("regions", &mut scripts_bytes),
                Phase::System(i) => scripts_bytes.extend((*i as u64).to_le_bytes()),
            }
        }

        let mut world = World::new();
        let mut definitions = project.game.definitions.clone();
        play::add_tag_effects(&mut definitions);
        let content = Content::new(definitions).map_err(|e| Error::Ugas(e.to_string()))?;
        kepler_ugas::install(&mut world, Arc::new(content));
        let mut random = Pcg32::new(seed, 1);
        let mut entities = Vec::new();
        let mut instances = BTreeMap::new();
        let mut controlled = BTreeMap::new();
        let mut roles: BTreeMap<String, Vec<Entity>> = project
            .roles
            .iter()
            .map(|role| (role.name.clone(), Vec::new()))
            .collect();
        for scene in &project.game.scenes {
            for placement in &scene.placements {
                let entity = world.spawn();
                let seed = u64::from(random.next_u32());
                kepler_ugas::add_controller(&mut world, entity, placement.config, seed)
                    .map_err(|e| Error::Ugas(format!("{e:?}")))?;
                entities.push(entity);
                if let Some(instance) = &placement.instance {
                    instances.entry(instance.clone()).or_insert(entity);
                }
                if let Some(player) = placement.player {
                    controlled.entry(player).or_insert(entity);
                }
                for role in &project.roles {
                    let named = |name: &String| {
                        placement.instance.as_ref() == Some(name) || placement.controller == *name
                    };
                    if role.controls.iter().any(named)
                        && let Some(entities) = roles.get_mut(&role.name)
                    {
                        entities.push(entity);
                    }
                }
            }
        }
        // UGAS §18.3: the regions, then the placements, then who is inside.
        let regions = scene::build(project, &entities, &mut world)?;
        scene::regions(&mut world, &regions);
        world.set_resource(Pending::default());
        world.set_resource(Stream(Pcg32::new(seed, 2)));
        let by_role = roles.values().any(|entities| !entities.is_empty());
        if by_role {
            controlled.clear();
        }
        if !project.roles.is_empty() {
            world.set_resource(Seated::default());
        }
        // Without a grant bound to an input, no input activates anything: the world holds no state
        // for it. Who controls what still counts, for systems and cameras.
        let binds = project.game.documents.iter().any(|d| binds_input(&d.value));
        let triggers_abilities = binds && (by_role || !controlled.is_empty());
        if triggers_abilities {
            world.set_resource(On::default());
        }
        let allowed: BTreeMap<String, BTreeSet<String>> = (project.roles.iter())
            .map(|role| {
                let actions = roles::actions_of(&project.game.documents, role);
                (role.name.clone(), actions)
            })
            .collect();
        let mut content = content_hash(&project.name, &project.game.documents, &project.bodies);
        if !allowed.is_empty() {
            // The world holds the seats, and each role's actions decide which pads count: a replay
            // of other roles can't match. A project without roles keeps its hash.
            content = allowed_hash(content, &allowed);
        }
        if by_role {
            // Which entities a role controls decides where input goes: a replay of other roles
            // can't match.
            content = roles_hash(content, &roles);
        }
        let starts = starts::resolve(project, &entities)?;
        content = starts::hash(content, &starts);
        // Each part that a system declares, once, before the first tick. All are checked first,
        // since the world panics on a name it already has.
        let mut parts: BTreeMap<&str, &Access> = BTreeMap::new();
        for step in &tick {
            let system = ordered[step.script]
                .system(&step.name)
                .expect("checked above");
            for access in system.reads.iter().chain(&system.writes) {
                let first = parts.entry(access.name()).or_insert(access);
                if std::mem::discriminant(*first) != std::mem::discriminant(access) {
                    return Err(Error::TwoKinds(access.name().to_owned()));
                }
            }
        }
        let taken = world
            .part_hashes()
            .map_err(|e| Error::Ugas(e.to_string()))?;
        if let Some(name) = parts
            .iter()
            .find(|(name, access)| {
                matches!(access, Access::Component(_)) && [OUTCOME, RESETS].contains(name)
            })
            .map(|(name, _)| name)
        {
            return Err(Error::NotAResource((*name).to_owned()));
        }
        if let Some(name) = parts
            .keys()
            .find(|name| **name == "world" || taken.contains_key(**name))
        {
            return Err(Error::Taken((*name).to_owned()));
        }
        for access in parts.into_values() {
            add_part(&mut world, access);
        }
        starts::write(&starts, &mut world)?;

        Ok(Self {
            name: project.name.clone(),
            world,
            scripts: ordered,
            tick,
            order,
            regions,
            instances,
            placements: entities,
            actions: input_actions(&project.game.documents),
            triggers: triggers(&project.game.documents),
            controlled,
            triggers_abilities,
            roles,
            allowed,
            by_role,
            numbered: numbered(&project.roles),
            content,
            scripts_hash: if scripts_bytes.is_empty() {
                0
            } else {
                xxh3_64(&scripts_bytes)
            },
            seed,
            failures: Vec::new(),
        })
    }

    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// For a replay: the engine, the project's name and documents, the blocks' scripts and the seed.
    #[must_use]
    pub fn header(&self) -> Header {
        Header {
            build: kepler_replay::build(),
            content: self.content,
            scripts: self.scripts_hash,
            seed: self.seed,
        }
    }

    /// The systems that failed since the last call, each with its tick. A system that fails
    /// changes nothing, and the tick goes on with the next.
    pub fn take_failures(&mut self) -> Vec<String> {
        std::mem::take(&mut self.failures)
    }

    /// The values of a resource that block systems use, such as `drift.offset`. `None` if no
    /// system declares it.
    #[must_use]
    pub fn values(&self, name: &str) -> Option<Vec<f64>> {
        self.world
            .has_part::<Values>(name)
            .then(|| self.world.part::<Values>(name).0.clone())
    }

    /// How many times the world started again, and the outcome, as the project's systems say.
    #[must_use]
    pub fn session(&self) -> Session {
        session::read(|name| self.values(name))
    }

    /// The entity of a placement, by its instance name. In the first scene that has it.
    #[must_use]
    pub fn entity(&self, instance: &str) -> Option<Entity> {
        self.instances.get(instance).copied()
    }

    /// The entity of each placement, named or not, in the order of the scenes and their
    /// placements.
    #[must_use]
    pub fn placements(&self) -> &[Entity] {
        &self.placements
    }

    /// The entity that `player` controls: the one rule of their input, of a camera and a screen of
    /// that person, and of the systems that ask who controls an entity ([`Runtime::player_of`]).
    ///
    /// Where a role `controls` entities, the entity of the player's seat. Seats are numbered
    /// over the roles in the project's order: with a role of 1 seat first, the 2 seats of the next
    /// are players 1 and 2. A player whose number is among the seats of their role has the entity
    /// that the role `controls` at that place, so a seat keeps its entity when another one leaves.
    /// Another holder, such as one who chose the role, has the first entity that no such holder
    /// has, by their numbers, and the first one if none is left. A role without a limit has the
    /// numbers from its first on, as [`Seats`] gives it every newcomer then: a role after it has
    /// none. `None` for a player without a role, or whose role controls nothing.
    ///
    /// Where no role `controls` anything, the first placement with the player's `playerIndex`,
    /// whatever their role.
    ///
    /// Reads the world only, so who watches changes no state, and a rollback or a restore takes the
    /// seats back with the world.
    ///
    /// An entity that the world no longer has, such as one that a system despawned, is nobody's:
    /// `None` for its seat, and no other seat moves to another entity.
    #[must_use]
    pub fn seat_entity(&self, player: u32) -> Option<Entity> {
        self.resolved_seat(player)
            .filter(|entity| self.world.contains(*entity))
    }

    /// The entity of `player`'s seat by the tables of the start, alive or not.
    fn resolved_seat(&self, player: u32) -> Option<Entity> {
        if !self.by_role {
            return self.controlled.get(&player).copied();
        }
        let seated = self.world.resource::<Seated>();
        let index = usize::try_from(player).ok()?;
        let role = seated.0.get(index)?.as_ref()?;
        let entities = self.roles.get(role)?;
        // The place of a holder among the numbered seats, where the role has an entity.
        let place = |holder: usize| {
            let (first, end) = *self.numbered.get(role)?;
            let number = u32::try_from(holder).ok()?;
            if number < first || end.is_some_and(|end| number >= end) {
                return None;
            }
            let at = usize::try_from(number - first).ok()?;
            (at < entities.len()).then_some(at)
        };
        if let Some(at) = place(index) {
            return entities.get(at).copied();
        }
        let holders = (seated.0.iter().enumerate())
            .filter(|(_, held)| held.as_ref() == Some(role))
            .map(|(holder, _)| holder);
        let mut taken: BTreeSet<usize> = holders.clone().filter_map(place).collect();
        let free = |taken: &BTreeSet<usize>| (0..entities.len()).find(|at| !taken.contains(at));
        for _ in holders.filter(|holder| *holder < index && place(*holder).is_none()) {
            if let Some(at) = free(&taken) {
                taken.insert(at);
            }
        }
        entities.get(free(&taken).unwrap_or(0)).copied()
    }

    /// The player who controls `entity`, from 0: the first whose [`Runtime::seat_entity`] it is.
    /// `None` if nobody does. Block systems read it through `kepler_sdk::Tick::player_of`.
    #[must_use]
    pub fn player_of(&self, entity: Entity) -> Option<u32> {
        (0..MAX_PLAYERS).find(|player| self.seat_entity(*player) == Some(entity))
    }

    /// The player who controls each entity that somebody controls, as [`Runtime::player_of`] says.
    fn controlled(&self) -> BTreeMap<Entity, u32> {
        let mut found = BTreeMap::new();
        for player in 0..MAX_PLAYERS {
            if let Some(entity) = self.seat_entity(player) {
                found.entry(entity).or_insert(player);
            }
        }
        found
    }

    fn check(&self, actions: &BTreeMap<String, f64>) -> Result<(), Error> {
        for (name, value) in actions {
            if !self.actions.contains(name) {
                return Err(Error::NoAction(name.clone()));
            }
            if !value.is_finite() {
                return Err(Error::NotFinite(name.clone()));
            }
        }
        Ok(())
    }

    /// Whether the role that the world gives `player` may send `actions`. Anyone may in a project
    /// without roles.
    fn may_send(&self, player: usize, actions: &BTreeMap<String, f64>) -> bool {
        if self.allowed.is_empty() {
            return true;
        }
        let seated = self.world.resource::<Seated>();
        let role = seated.0.get(player).and_then(Option::as_ref);
        roles::may_send(role.and_then(|role| self.allowed.get(role)), actions)
    }

    /// Whether the runtime takes this pad of `player` at the tick that runs next, as
    /// [`Pads::pads`] decides it: for whoever writes down what a run took, such as for its replay.
    #[must_use]
    pub fn takes(&self, player: usize, pad: &Pad) -> bool {
        self.check(pad).is_ok() && self.may_send(player, pad)
    }

    /// The values of the session's parts that systems declare.
    fn session_values(&self) -> Vec<(&'static str, Vec<f64>)> {
        [OUTCOME, RESETS]
            .into_iter()
            .filter(|name| self.world.has_part::<Values>(name))
            .map(|name| (name, self.world.part::<Values>(name).0.clone()))
            .collect()
    }

    /// Gives `player` the role named `role`, or none, in the world: their input actions then
    /// activate abilities on the entities that the role `controls`. A server calls it as
    /// [`Seats::join`] gives roles. Returns `false`, and changes nothing, for a player who can't play
    /// or a role the project lacks.
    pub fn seat(&mut self, player: u32, role: Option<&str>) -> bool {
        let Some(index) = usize::try_from(player)
            .ok()
            .filter(|_| player < MAX_PLAYERS)
        else {
            return false;
        };
        if role.is_some_and(|role| !self.roles.contains_key(role)) {
            return false;
        }
        if self.allowed.is_empty() {
            // No roles: nobody holds one.
            return true;
        }
        let before = self.seat_entities();
        let mut seated = self.world.resource_mut::<Seated>();
        if seated.0.len() <= index {
            seated.0.resize(index + 1, None);
        }
        let role = role.map(str::to_owned);
        if seated.0[index] == role {
            return true;
        }
        seated.0[index] = role;
        drop(seated);
        if !self.by_role || !self.triggers_abilities {
            // Input goes by `playerIndex`, or activates nothing: the role only says which actions
            // the player may send.
            return true;
        }
        // The edges of the last role end with it, and those of each player whose entity changed
        // with it, such as a holder who moves on when a numbered one joins: the new entity sees
        // held actions as pressed now, and never the release of a press it didn't get.
        let after = self.seat_entities();
        let mut on = self.world.resource_mut::<On>();
        for (held, player) in on.0.iter_mut().zip(0..) {
            if player == index || before.get(player) != after.get(player) {
                held.clear();
            }
        }
        true
    }

    /// The entity of each player's seat, as [`Runtime::seat_entity`] says.
    fn seat_entities(&self) -> Vec<Option<Entity>> {
        (0..MAX_PLAYERS)
            .map(|player| self.seat_entity(player))
            .collect()
    }

    /// Takes an input of a run: actions as [`Game::input`] takes them, a seat as [`Runtime::seat`]
    /// gives it.
    ///
    /// # Errors
    /// If the actions aren't the project's, or the seat is for a player who can't play or a role
    /// the project lacks. Nothing changed.
    pub fn apply(&mut self, input: &Input) -> Result<(), Error> {
        match input {
            Input::Actions(actions) => self.input(actions),
            Input::Seat(Seat { seat, role }) => {
                if self.seat(*seat, role.as_deref()) {
                    Ok(())
                } else if *seat >= MAX_PLAYERS {
                    Err(Error::NoPlayer(*seat))
                } else {
                    Err(Error::NoRole(role.clone().unwrap_or_default()))
                }
            }
        }
    }

    /// The entity whose abilities the input of `player` activates: the one they control.
    fn controlled_by(&self, player: usize) -> Option<Entity> {
        u32::try_from(player)
            .ok()
            .and_then(|player| self.seat_entity(player))
    }

    /// Activates the abilities that the actions of this tick trigger, for each player in order, and
    /// each action by name. Every grant of the action is tried, as UGAS §11.9 says: one that fails
    /// its checks says so in the events of UGAS, like any other activation.
    fn trigger_abilities(&mut self) {
        if !self.triggers_abilities {
            return;
        }
        let pending = self.world.resource::<Pending>().0.clone();
        let before = std::mem::take(&mut self.world.resource_mut::<On>().0);
        let players = pending.len().max(before.len());
        let mut now = Vec::with_capacity(players);
        let none = BTreeSet::new();
        for player in 0..players {
            let on: BTreeSet<String> = pending
                .get(player)
                .into_iter()
                .flatten()
                .filter(|(_, value)| **value != 0.0)
                .map(|(name, _)| name.clone())
                .collect();
            let was = before.get(player).unwrap_or(&none);
            if let Some(entity) = self.controlled_by(player) {
                for name in on.union(was) {
                    let trigger = self.triggers.get(name).copied().unwrap_or(Trigger::Never);
                    if trigger.fires(was.contains(name), on.contains(name)) {
                        kepler_ugas::trigger(&mut self.world, entity, InputId::of(name), None);
                    }
                }
            }
            now.push(on);
        }
        self.world.resource_mut::<On>().0 = now;
    }

    /// Runs each step of the tick in its order.
    fn run_steps(&mut self) {
        self.trigger_abilities();
        let actions = self.world.resource::<Pending>().0.clone();
        let random = self.world.resource::<Stream>().0.clone();
        let controlled = self.controlled();
        let mut host = Host {
            actions,
            random,
            controlled,
        };
        for phase in &self.order {
            let step = match phase {
                Phase::Ugas => {
                    kepler_ugas::tick(&mut self.world);
                    continue;
                }
                Phase::Physics => {
                    scene::physics(&mut self.world);
                    continue;
                }
                Phase::Regions => {
                    scene::regions(&mut self.world, &self.regions);
                    continue;
                }
                Phase::System(i) => &self.tick[*i],
            };
            let before = self.session_values();
            let script = &mut self.scripts[step.script];
            if let Err(failure) = script.run_system(&step.name, &mut self.world, &mut host) {
                let tick = self.world.tick();
                self.failures.push(format!("tick {tick}: {failure}"));
            }
            // A system that writes a wrong session changes nothing there.
            for (name, value) in before {
                let mut part = self.world.part_mut::<Values>(name);
                if let Err(why) = session::check(name, &part.0) {
                    part.0 = value;
                    let tick = self.world.tick();
                    self.failures
                        .push(format!("tick {tick}: system {}: {why}", step.name));
                }
            }
        }
        self.world.resource_mut::<Stream>().0 = host.random;
        self.world
            .resource_mut::<Pending>()
            .0
            .iter_mut()
            .for_each(BTreeMap::clear);
    }
}

impl Game for Runtime {
    const NAME: &'static str = "kepler-runtime";
    type Input = Actions;
    type Error = Error;

    fn input(&mut self, input: &Actions) -> Result<(), Error> {
        if input.player >= MAX_PLAYERS {
            return Err(Error::NoPlayer(input.player));
        }
        self.check(&input.values)?;
        let player = usize::try_from(input.player).expect("below MAX_PLAYERS");
        let mut pending = self.world.resource_mut::<Pending>();
        if pending.0.len() <= player {
            pending.0.resize(player + 1, BTreeMap::new());
        }
        pending.0[player].clone_from(&input.values);
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.run_steps();
        // An empty schedule checks what the steps touched, and counts the tick. Block systems
        // refuse a NaN themselves, but the hash says so too. Either names the step by its part.
        let named = |error| match error {
            kepler_ecs::Error::NonFinite { part, .. } => kepler_ecs::Error::NonFinite {
                system: culprit(&part).into(),
                part,
            },
            other => other,
        };
        Schedule::new().tick(&mut self.world).map_err(named)?;
        self.world.hash().map_err(named)?;
        Ok(())
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }
}

impl Pads for Runtime {
    type Pad = Pad;

    /// A pad with an action that the project doesn't have, or a value that isn't finite, counts as
    /// an empty one: a peer can't make the others fail. So does a pad that the player's role
    /// refuses, by the rule of [`Seats::allows`], and any pad of a player without a role, in a
    /// project with roles. Each peer reads the roles from the world, so all decide the same.
    fn pads(&mut self, pads: &[Pad]) {
        let mut pads: Vec<_> = pads
            .iter()
            .take(MAX_PLAYERS as usize)
            .enumerate()
            .map(|(player, pad)| {
                if self.takes(player, pad) {
                    pad.clone()
                } else {
                    Pad::new()
                }
            })
            .collect();
        let mut pending = self.world.resource_mut::<Pending>();
        // Players that sent no pad keep their place, with no actions.
        let known = pending.0.len().max(pads.len());
        pads.resize(known, Pad::new());
        pending.0 = pads;
    }
}

/// The step that writes a part. Block systems can't declare one of the engine's.
fn culprit(part: &str) -> &'static str {
    if part == kepler_physics::Physics::NAME {
        "physics"
    } else if part == kepler_spatial::Regions::NAME || part == crossing::Applied::NAME {
        "regions"
    } else if part.starts_with("ugas.") {
        "ugas"
    } else {
        "blocks"
    }
}

fn add_part(world: &mut World, access: &Access) {
    // The name comes from a script, so the world owns it and frees it when it drops.
    let name = access.name().to_owned();
    match access {
        Access::Component(_) => world.add_part(name, Table::default()),
        Access::Resource(_) => world.add_part(name, Values::default()),
    }
}

/// The names of the project's `InputAction` documents.
fn input_actions(documents: &[Document]) -> BTreeSet<String> {
    documents
        .iter()
        .filter(|d| d.kind == Kind::InputAction)
        .filter_map(Document::name)
        .map(str::to_owned)
        .collect()
}

/// Whether `value` holds an `inputId` anywhere, such as in an ability that a controller or an effect
/// grants.
fn binds_input(value: &Value) -> bool {
    match value {
        Value::Map(map) => map
            .iter()
            .any(|(key, value)| key == "inputId" || binds_input(value)),
        Value::List(list) => list.iter().any(binds_input),
        _ => false,
    }
}

/// The trigger of each `InputAction` document, by its name. `OnPressed` if it names none.
fn triggers(documents: &[Document]) -> BTreeMap<String, Trigger> {
    documents
        .iter()
        .filter(|d| d.kind == Kind::InputAction)
        .filter_map(|d| {
            let trigger = d.value.as_map()?.get("triggerBehavior");
            let trigger = match trigger.and_then(Value::as_text) {
                None | Some("OnPressed") => Trigger::Pressed,
                Some("OnReleased") => Trigger::Released,
                Some("WhileHeld") => Trigger::Held,
                Some(_) => Trigger::Never,
            };
            Some((d.name()?.to_owned(), trigger))
        })
        .collect()
}

/// The actions of an `InputActionSet` document.
pub(crate) fn set_actions<'a>(documents: &'a [Document], set: &str) -> Vec<&'a str> {
    documents
        .iter()
        .filter(|d| d.kind == Kind::InputActionSet && d.name() == Some(set))
        .filter_map(|d| d.value.as_map()?.get("actions")?.as_list())
        .flatten()
        .filter_map(Value::as_text)
        .collect()
}

/// Every value of the documents counts, also a description. Comments, the order of keys and how
/// the documents are spread over files don't. The bodies count too, in their order: they live in
/// `project.toml`, not in a document, and change the world as much.
fn content_hash(name: &str, documents: &[Document], bodies: &[Body]) -> u64 {
    let mut bytes = vec![];
    write_text(name, &mut bytes);
    for document in documents {
        write_text(document.kind.name(), &mut bytes);
        write(&document.value, &mut bytes);
    }
    write_text("bodies", &mut bytes);
    bytes.extend((bodies.len() as u64).to_le_bytes());
    for body in bodies {
        write_body(body, &mut bytes);
    }
    xxh3_64(&bytes)
}

/// The seats of each role, numbered over the roles in the order of the project: the first number
/// and the one after the last, `None` for a role without a limit. A role after one without a limit
/// has no numbered seats.
fn numbered(roles: &[kepler_project::Role]) -> BTreeMap<String, (u32, Option<u32>)> {
    let mut numbered = BTreeMap::new();
    let mut next = Some(0_u32);
    for role in roles {
        let Some(first) = next else {
            break;
        };
        let end = role.seats.map(|seats| first.saturating_add(seats));
        numbered.entry(role.name.clone()).or_insert((first, end));
        next = end;
    }
    numbered
}

/// `content` with the actions that each role may send, both by name.
fn allowed_hash(content: u64, allowed: &BTreeMap<String, BTreeSet<String>>) -> u64 {
    let mut bytes = content.to_le_bytes().to_vec();
    write_text("seats", &mut bytes);
    for (name, actions) in allowed {
        write_text(name, &mut bytes);
        bytes.extend((actions.len() as u64).to_le_bytes());
        for action in actions {
            write_text(action, &mut bytes);
        }
    }
    xxh3_64(&bytes)
}

/// `content` with the entities of each role, by name, in the order of the placements.
fn roles_hash(content: u64, roles: &BTreeMap<String, Vec<Entity>>) -> u64 {
    let mut bytes = content.to_le_bytes().to_vec();
    write_text("roles", &mut bytes);
    for (name, entities) in roles {
        write_text(name, &mut bytes);
        bytes.extend((entities.len() as u64).to_le_bytes());
        for entity in entities {
            bytes.extend(entity.to_bits().to_le_bytes());
        }
    }
    xxh3_64(&bytes)
}

fn write_body(body: &Body, to: &mut Vec<u8>) {
    let numbers = |numbers: &[f64], to: &mut Vec<u8>| {
        for number in numbers {
            // Adding zero turns -0 into 0, which is equal to it.
            to.extend((number + 0.0).to_bits().to_le_bytes());
        }
    };
    write_text(&body.placement, to);
    match body.shape {
        Shape::Sphere { radius } => {
            to.push(0);
            numbers(&[radius], to);
        }
        Shape::Box { half } => {
            to.push(1);
            numbers(&half, to);
        }
        Shape::Capsule { length, radius } => {
            to.push(2);
            numbers(&[length, radius], to);
        }
    }
    to.push(match body.motion {
        Motion::Static => 0,
        Motion::Dynamic => 1,
    });
    numbers(&body.velocity, to);
}

/// Writes a value in the one form that all equal values share.
fn write(value: &Value, to: &mut Vec<u8>) {
    match value {
        Value::Null => to.push(0),
        Value::Bool(value) => to.extend([1, u8::from(*value)]),
        Value::Number(value) => {
            to.push(2);
            // Adding zero turns -0 into 0, which is equal to it.
            to.extend((value + 0.0).to_bits().to_le_bytes());
        }
        Value::Text(value) => {
            to.push(3);
            write_text(value, to);
        }
        Value::List(items) => {
            to.push(4);
            to.extend((items.len() as u64).to_le_bytes());
            items.iter().for_each(|item| write(item, to));
        }
        Value::Map(map) => {
            let mut entries: Vec<_> = map.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            to.push(5);
            to.extend((entries.len() as u64).to_le_bytes());
            for (key, value) in entries {
                write_text(key, to);
                write(value, to);
            }
        }
    }
}

fn write_text(text: &str, to: &mut Vec<u8>) {
    to.extend((text.len() as u64).to_le_bytes());
    to.extend(text.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bad_value_names_the_step_that_writes_its_part() {
        assert_eq!(culprit(kepler_physics::Physics::NAME), "physics");
        assert_eq!(culprit(kepler_spatial::Regions::NAME), "regions");
        assert_eq!(culprit("runtime.applied"), "regions");
        assert_eq!(culprit("ugas.clock"), "ugas");
        assert_eq!(culprit("drift.offset"), "blocks");
    }
}
