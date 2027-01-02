//! Any project, run by `kepler-runtime` and shown with nothing of its game (decision 0012): its
//! bodies are drawn where physics has them, its screens read the runtime's resources by their own
//! names, and the session says how often the world started again and how it ended.

mod doing;
mod facts;
mod mark;
mod region;

use crate::figure::Posed;
use crate::presented::{Models, Table};
use crate::show::{Place, Seen, Show, Taped};
use doing::{Puppet, shown_velocity};
use kepler_audio::{Cue, Kind};
use kepler_content::{Files, Placement};
use kepler_ecs::Entity;
use kepler_math::{Quat, Transform, Vec3};
use kepler_physics::Physics;
use kepler_project::{Camera, Motion, OWN, Project, Role, Shape};
use kepler_render::{Material, Thing};
use kepler_replay::{Game, Recorder};
use kepler_runtime::{Actions, Input, OUTCOME, Runtime, Seat, Session};
use kepler_script::{Script, Values as Resource};
use kepler_ugas::Anchor;
use kepler_ui::{Names, Screen, Values};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

#[cfg(not(target_arch = "wasm32"))]
mod disk;
#[cfg(not(target_arch = "wasm32"))]
pub use disk::{Natives, open, open_native};

/// The scripts of the project's blocks, new for each start, by block, each with its hash.
pub type Scripts = Box<dyn Fn() -> Result<BTreeMap<String, (Script, u64)>, String>>;

/// The seed of a project in the player. A replay of the window isn't kept yet, so any seed does.
pub const PROJECT_SEED: u64 = 7;

/// The flag of an outcome that is for the player of this show.
const MINE: &str = "session.outcome.mine";

const STILL: [u8; 3] = [150, 150, 140];
const MOVING: [u8; 3] = [69, 123, 157];
const FOCUS: [u8; 3] = [231, 111, 81];
/// The radius of the mark of a followed placement that has no body, in metres.
const MARK: f32 = 0.25;

/// The runtime of a project, with the actions that each player holds. The runtime forgets the
/// actions after each tick, so a playtest sends the held ones again at each tick (`kepler play`).
/// The player sends an input only when a key changes, so this sends the held ones before each tick.
/// A host's steps also give seats: see [`Input`].
pub struct Played {
    runtime: Runtime,
    /// By player, the last actions that it sent.
    held: BTreeMap<u32, Actions>,
    /// The tick of the world that [`held`](Self::held) is for.
    at: u64,
    /// What was held at the start of each recent tick. It isn't in the world, so a load of an
    /// older state, such as a prediction that rewinds to a server's snapshot, takes it from here:
    /// the ticks run again hold what they held then, not what is held now.
    history: BTreeMap<u64, BTreeMap<u32, Actions>>,
}

/// Ten seconds between two snapshots, so that `kepler replay` and the editor go to any tick soon.
const EVERY: u64 = 600;

/// How many ticks of [`Played::history`] stay, far more than a prediction runs ahead of the
/// server's newest snapshot.
const HELD_HISTORY: u64 = 1024;

impl Played {
    fn new(runtime: Runtime) -> Self {
        let at = runtime.world().tick();
        Self {
            runtime,
            held: BTreeMap::new(),
            at,
            history: BTreeMap::from([(at, BTreeMap::new())]),
        }
    }

    /// After a load of another tick, holds what was held at its start. A tick without a record,
    /// such as one newer than any that ran here, keeps what is held now.
    fn sync(&mut self) {
        let tick = self.runtime.world().tick();
        if tick == self.at {
            return;
        }
        if let Some(held) = self.history.get(&tick) {
            self.held.clone_from(held);
        }
        // What was recorded after it is another timeline's, and runs again from here.
        self.history.split_off(&(tick + 1));
        self.at = tick;
    }
}

impl Played {
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }
}

impl Game for Played {
    const NAME: &'static str = Runtime::NAME;
    type Input = Input;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.sync();
        self.runtime.apply(input)?;
        match input {
            Input::Actions(actions) => _ = self.held.insert(actions.player, actions.clone()),
            // What the player before held isn't for the next one of that number.
            Input::Seat(seat) => _ = self.held.remove(&seat.seat),
        }
        Ok(())
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.sync();
        for held in self.held.values() {
            self.runtime
                .input(held)
                .expect("the runtime took these actions before");
        }
        self.runtime.tick()?;
        self.at = self.runtime.world().tick();
        self.history.insert(self.at, self.held.clone());
        self.history = self
            .history
            .split_off(&self.at.saturating_sub(HELD_HISTORY));
        Ok(())
    }

    fn world(&self) -> &kepler_ecs::World {
        self.runtime.world()
    }

    fn world_mut(&mut self) -> &mut kepler_ecs::World {
        self.runtime.world_mut()
    }
}

/// The project in a run that peers share: each gives its pads for each tick, so nothing is held.
impl kepler_rollback::Pads for Played {
    type Pad = kepler_runtime::Pad;

    fn pads(&mut self, pads: &[Self::Pad]) {
        self.runtime.pads(pads);
    }
}

/// The runtime of a project for a replay, whose ticks each have all their actions.
struct Tape(Runtime);

impl Game for Tape {
    const NAME: &'static str = Runtime::NAME;
    type Input = Input;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.0.apply(input)
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.0.tick()
    }

    fn world(&self) -> &kepler_ecs::World {
        self.0.world()
    }

    fn world_mut(&mut self) -> &mut kepler_ecs::World {
        self.0.world_mut()
    }
}

/// Shows a project. The person plays as player 0, with the first role, or as the player that a
/// server gives.
pub struct ProjectShow {
    project: Project,
    scripts: Scripts,
    seed: u64,
    /// The resources that the project's systems declare, whose first value a screen can name.
    resources: Vec<String>,
    /// What a screen can name of an entity.
    facts: facts::Facts,
    /// What draws each figure of the figure map. `None` draws each body as its shape.
    models: Option<Models>,
    /// The screen of each mark of the figure map that shows one.
    overs: Vec<Option<mark::Over>>,
    /// What each entity that a model draws does.
    puppets: BTreeMap<Entity, Puppet>,
    /// The cues since the last [`heard`](Show::heard).
    heard: Vec<Cue>,
    /// The events of UGAS at the last [`see`](Show::see). UGAS keeps the events of the last
    /// moment into the next tick, and a cue is heard once.
    events: Vec<kepler_ugas::Event>,
    /// The player whose outcome is the person's own, `None` while they watch.
    viewer: Option<u32>,
    /// The role of the seat that a server gave. The first role's until then.
    role: Option<String>,
}

impl ProjectShow {
    /// # Errors
    /// If the project can't start.
    pub fn new(project: Project, scripts: Scripts, seed: u64) -> Result<Self, String> {
        let runtime = Runtime::new(&project, scripts()?, seed)
            .map_err(|e| format!("the project can't start: {e}"))?;
        let resources = resources(&runtime);
        let facts = facts::Facts::new(&project.game);
        let mut seen = BTreeSet::new();
        let named = resources.iter().cloned().chain(facts.numbers());
        for name in named.chain(facts.texts()) {
            if !seen.insert(name.clone()) {
                return Err(format!(
                    "two values of the screens are named {name}: rename one of them"
                ));
            }
        }
        Ok(Self {
            project,
            scripts,
            seed,
            resources,
            facts,
            models: None,
            overs: vec![],
            puppets: BTreeMap::new(),
            heard: vec![],
            events: vec![],
            viewer: Some(0),
            role: None,
        })
    }

    /// The player whose outcome is the person's own.
    #[cfg(test)]
    pub fn viewer(&self) -> Option<u32> {
        self.viewer
    }

    /// Draws the figures of the figure map with `models`.
    #[must_use]
    pub fn with_models(self, models: Models) -> Self {
        Self {
            models: Some(models),
            ..self
        }
    }

    /// The controller of the placement `instance`, if a scene places it.
    fn controller(&self, instance: &str) -> Option<&str> {
        (self.project.game.scenes.iter())
            .flat_map(|scene| &scene.placements)
            .find(|p| p.instance.as_deref() == Some(instance))
            .map(|p| p.controller.as_str())
    }

    /// The tags of the figure map that `entity` holds now, or one below them, as UGAS counts them.
    fn tags(&self, runtime: &Runtime, entity: Entity) -> Vec<String> {
        let Some(view) = kepler_ugas::view(runtime.world(), entity) else {
            return vec![];
        };
        (self.project.figures.iter())
            .filter_map(|figure| match &figure.draws {
                kepler_project::Drawn::Tag(tag) => Some(tag),
                _ => None,
            })
            .filter(|tag| view.all_tag_count(kepler_ugas::TagId::of(tag)) > 0)
            .cloned()
            .collect()
    }

    /// The model that draws an entity in its clip of this tick, and how that is turned, if a
    /// figure draws it by its instance, its controller or one of its tags. It is at `at` and goes
    /// at `velocity`, in metres in a second. See [`Puppet::step`].
    fn posed(
        &mut self,
        runtime: &Runtime,
        entity: Entity,
        named: Named<'_>,
        at: Transform,
        velocity: Vec3,
    ) -> Option<(Posed, Quat)> {
        let models = self.models.as_ref()?;
        let figures = &self.project.figures;
        let tags = self.tags(runtime, entity);
        let tags: Vec<&str> = tags.iter().map(String::as_str).collect();
        let (instance, controller) = match named {
            Named::Instance(instance) => (Some(instance), self.controller(instance)),
            Named::Controller(controller) => (None, Some(controller)),
        };
        let figure = kepler_project::figure_of(figures, instance, controller, &tags)?;
        let index = figures.iter().position(|f| std::ptr::eq(f, figure))?;
        let character = models.characters.get(index)?.clone();
        let tick = runtime.world().tick();
        let view = kepler_ugas::view(runtime.world(), entity);
        let puppet = (self.puppets.entry(entity))
            .or_insert_with(|| Puppet::new(index, &character, at.rotation, tick));
        puppet.draw_as(index, &character, tick);
        let rotation = puppet.step(&character, figure, view.as_ref(), at, velocity, tick);
        let [x, y, z] = figure.offset;
        let posed = Posed {
            animator: puppet.animator,
            tick,
            scale: figure.scale,
            stretch: crate::figure::PLAIN,
            offset: Vec3::new(x, y, z),
            ik: puppet.ik.clone(),
            character,
        };
        Some((posed, rotation))
    }

    /// Takes in the cues of UGAS since the last call, each heard from its target.
    fn listen(&mut self, runtime: &Runtime) {
        let world = runtime.world();
        let events = world.resource::<kepler_ugas::Events>().as_slice().to_vec();
        let content = kepler_ugas::content_of(world);
        for event in &events {
            let kepler_ugas::EventKind::Cue { kind, tag } = event.kind else {
                continue;
            };
            if self.events.contains(event) {
                continue;
            }
            let Some(effect) = content.effect(event.effect) else {
                continue;
            };
            let Some(tag) = effect.cues.iter().find(|cue| cue.id() == tag) else {
                continue;
            };
            let kind = match kind {
                kepler_ugas::CueKind::Execute => Kind::Execute,
                kepler_ugas::CueKind::Add => Kind::Add,
                kepler_ugas::CueKind::Remove => Kind::Remove,
            };
            self.heard
                .push(Cue::new(tag.name(), &effect.name, kind).from(event.target.to_bits()));
        }
        self.events = events;
    }

    /// The numbers and flags that the project's screens may name: each resource that a system
    /// declares, by its own name, the session's, and those of an entity.
    pub fn names(&self) -> (Vec<String>, Vec<String>) {
        let mut numbers = self.resources.clone();
        for name in Session::NUMBERS {
            if !numbers.iter().any(|n| n == name) {
                numbers.push((*name).to_owned());
            }
        }
        numbers.extend(self.facts.numbers());
        let mut flags = vec![OUTCOME.to_owned(), MINE.to_owned()];
        flags.extend(self.facts.flags());
        (numbers, flags)
    }

    /// Reads screens with [`names`](Self::names), each with its name.
    ///
    /// # Errors
    /// All that is wrong with them.
    pub fn screens(&self, texts: &[(&str, &str)]) -> Result<Vec<Screen>, String> {
        let (numbers, flags) = self.names();
        let numbers: Vec<&str> = numbers.iter().map(String::as_str).collect();
        let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
        let texts_of = self.facts.texts();
        let words: Vec<&str> = texts_of.iter().map(String::as_str).collect();
        let names = Names {
            numbers: &numbers,
            flags: &flags,
            texts: &words,
        };
        crate::hud::read(texts, "", &names)
    }

    pub fn project(&self) -> &Project {
        &self.project
    }

    /// The camera of the seat: the one that its role names, else the project's first. The first
    /// while the person watches.
    fn camera(&self) -> Option<&Camera> {
        let cameras = &self.project.cameras;
        let role = self.viewer.and_then(|_| self.seat_role());
        let named = role.and_then(|role| role.camera.as_deref());
        let named = named.and_then(|name| cameras.iter().find(|c| c.name == name));
        named.or(cameras.first())
    }

    /// The entity that the camera follows: the seat's own for a camera that follows it, else the
    /// instance that the camera names. Else the first body that the seat's role controls, in the
    /// project's order, as `Player` picks the first seen focus. Without such a body, the first
    /// instance that the role controls. Without a seat from a server, the first role's. A role
    /// that the project lacks follows nothing.
    fn focus(&self, runtime: &Runtime) -> Option<Entity> {
        match self.camera().and_then(|c| c.follow.as_deref()) {
            // Who watches has no entity of a seat: the first role's body then, as without `follow`.
            Some(OWN) => {
                if let Some((entity, _)) = self.own(runtime) {
                    return Some(entity);
                }
            }
            Some(follow) => return runtime.entity(follow),
            None => {}
        }
        let controls = &self.seat_role()?.controls;
        let instance = (self.project.bodies.iter())
            .map(|body| body.placement.as_str())
            .find(|placement| controls.iter().any(|c| c == placement))
            .or_else(|| controls.first().map(String::as_str))?;
        runtime.entity(instance)
    }

    /// The entities that the camera of the seat frames: each placement whose instance or
    /// controller it names, in the order of the scenes. Empty for a camera that doesn't frame.
    fn framed(&self, runtime: &Runtime) -> BTreeSet<Entity> {
        let Some(frame) = self.camera().and_then(|c| c.frame.as_ref()) else {
            return BTreeSet::new();
        };
        let placements = (self.project.game.scenes.iter()).flat_map(|scene| &scene.placements);
        placements
            .zip(runtime.placements())
            .filter(|(p, _)| {
                (frame.names.iter()).any(|n| p.instance.as_ref() == Some(n) || p.controller == *n)
            })
            .map(|(_, &entity)| entity)
            .collect()
    }

    /// The role of the seat, or the first role without one from a server. `None` for a role that
    /// the project lacks.
    fn seat_role(&self) -> Option<&Role> {
        let mut roles = self.project.roles.iter();
        match &self.role {
            Some(name) => roles.find(|role| role.name == *name),
            None => roles.next(),
        }
    }

    /// The person's own entity, with its placement: the one of their seat, as the runtime says.
    /// Where it can't, the first placement that the seat's role controls, in the order of the
    /// scenes. `None` while they watch, or if the role controls nothing.
    fn own(&self, runtime: &Runtime) -> Option<(Entity, &Placement)> {
        let player = self.viewer?;
        let controls = &self.seat_role()?.controls;
        let mut placements = (self.project.game.scenes.iter())
            .flat_map(|scene| &scene.placements)
            .zip(runtime.placements());
        let found = match runtime.seat_entity(player) {
            Some(seated) => placements.find(|(_, entity)| **entity == seated),
            None => placements.find(|(p, _)| {
                let mut names = controls.iter();
                names.any(|name| p.instance.as_ref() == Some(name) || p.controller == *name)
            }),
        };
        found.map(|(p, &entity)| (entity, p))
    }

    /// The placement of an entity.
    fn placement(&self, runtime: &Runtime, entity: Entity) -> Option<&Placement> {
        (self.project.game.scenes.iter())
            .flat_map(|scene| &scene.placements)
            .zip(runtime.placements())
            .find(|(_, e)| **e == entity)
            .map(|(p, _)| p)
    }

    /// What every screen may show now: the resources and the session.
    fn common_values(&self, runtime: &Runtime) -> Values {
        let mut values = Values::default();
        for name in &self.resources {
            if let Some(first) = runtime.values(name).and_then(|v| v.first().copied()) {
                values.set_number(name, first);
            }
        }
        let session = runtime.session();
        for (name, number) in session.numbers() {
            values.set_number(name, number);
        }
        let flags = session.flags(self.viewer);
        values.set_flag(OUTCOME, flags.iter().any(|f| f == OUTCOME));
        values.set_flag(MINE, flags.iter().any(|f| f == MINE));
        values
    }

    /// Where the placement of `entity` is when it has no body: at its anchor, turned as it was
    /// placed. `None` for a placement without a position, which is nowhere.
    fn placed(&self, runtime: &Runtime, entity: Entity) -> Option<Transform> {
        let placement = self.placement(runtime, entity)?;
        place(runtime, entity, placement.position, placement.rotation)
    }
}

/// How the figure map may know an entity, besides its tags.
#[derive(Clone, Copy)]
enum Named<'a> {
    /// A named placement: by its instance, else by its controller.
    Instance(&'a str),
    /// A placement without a name: by its controller only.
    Controller(&'a str),
}

/// Where an entity is: its anchor, else the position of its placement, turned as placed.
fn place(
    runtime: &Runtime,
    entity: Entity,
    position: Option<[f64; 3]>,
    rotation: Option<[f64; 4]>,
) -> Option<Transform> {
    let anchors = runtime.world().read::<Anchor>();
    let [x, y, z] = anchors
        .get(entity)
        .map(|anchor| anchor.position)
        .or(position)?;
    let rotation = rotation.map_or(Quat::IDENTITY, |[x, y, z, w]| Quat {
        x: small(x),
        y: small(y),
        z: small(z),
        w: small(w),
    });
    Some(Transform {
        position: Vec3::new(small(x), small(y), small(z)),
        rotation,
    })
}

/// Physics is in `f32`, and so is the picture.
#[expect(clippy::cast_possible_truncation, reason = "a place in metres")]
fn small(number: f64) -> f32 {
    number as f32
}

/// The project in `folder` of `files`.
///
/// # Errors
/// All that is wrong with it.
pub fn loaded_in(files: &dyn Files, folder: &Path) -> Result<Project, String> {
    kepler_project::load_in(files, folder).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        format!("{}: {}", folder.display(), lines.join("\n"))
    })
}

/// Where a served project keeps the cooked module of a block whose code is a script crate, as
/// `cooked/<block>.wasm`: a browser can't cook.
#[cfg(any(test, target_arch = "wasm32"))]
pub const COOKED: &str = "cooked";

/// The code of each block of `project` with systems, in `folder` of `files`, by block: a wasm file,
/// or for a script crate its module in [`COOKED`].
///
/// # Errors
/// A block without code, or code that can't be read.
#[cfg(any(test, target_arch = "wasm32"))]
pub fn code_in(
    files: &dyn Files,
    folder: &Path,
    project: &Project,
) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut code = BTreeMap::new();
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some(file) = &block.code else {
            return Err(format!(
                "the block `{}` has systems but no code",
                block.name
            ));
        };
        let file = if file.file_name().is_some_and(|name| name == "Cargo.toml") {
            folder.join(COOKED).join(format!("{}.wasm", block.name))
        } else {
            folder.join(file)
        };
        let bytes = files.read_whole(&file, MOST_CODE).map_err(|e| {
            format!(
                "the code of the block `{}`: {}: {e}",
                block.name,
                file.display()
            )
        })?;
        code.insert(block.name.clone(), bytes);
    }
    Ok(code)
}

/// Far more than the code of a block, or a screen, needs.
const MOST_CODE: u64 = 1 << 28;

/// The project in `folder` of `files`, as [`open`] gives it, with the code of [`code_in`].
///
/// # Errors
/// As [`open`].
#[cfg(test)]
pub fn open_in(
    files: &dyn Files,
    folder: &Path,
    seed: u64,
) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    let project = loaded_in(files, folder)?;
    let code = code_in(files, folder, &project)?
        .into_iter()
        .map(|(block, bytes)| {
            let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
            (block, (bytes, hash))
        })
        .collect();
    shown_in(files, folder, project, scripts_of(code), seed)
}

/// The scripts of `code`, new for each start.
#[cfg(not(target_arch = "wasm32"))]
fn scripts_of(code: BTreeMap<String, (Vec<u8>, u64)>) -> Scripts {
    Box::new(move || {
        let engine = kepler_script::Engine::new();
        let mut scripts = BTreeMap::new();
        for (block, (bytes, hash)) in &code {
            let script = Script::wasm(&engine, bytes)
                .map_err(|e| format!("the code of the block `{block}`: {e}"))?;
            scripts.insert(block.clone(), (script, *hash));
        }
        Ok(scripts)
    })
}

/// [`shown`], with the files of `files`.
///
/// # Errors
/// What is wrong with its screens, models or sounds, or if it can't start.
pub fn shown_in(
    files: &dyn Files,
    folder: &Path,
    project: Project,
    scripts: Scripts,
    seed: u64,
) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    let mut texts = vec![];
    for path in &project.presentation.screens {
        let text = screen_text(files, folder, path)?;
        texts.push((path.to_string_lossy().into_owned(), text));
    }
    let models = Models::load_in(files, &project, folder)?;
    let table = Table::load_in(files, &project, folder)?;
    let show = ProjectShow::new(project, scripts, seed)?
        .with_models(models)
        .with_marks(files, folder)?;
    let texts: Vec<(&str, &str)> = texts
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    let screens = show.screens(&texts)?;
    Ok((show, screens, table))
}

/// The text of a screen document.
fn screen_text(files: &dyn Files, folder: &Path, path: &Path) -> Result<String, String> {
    let file = folder.join(path);
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let bytes = files.read_whole(&file, MOST_CODE).map_err(|e| failed(&e))?;
    String::from_utf8(bytes).map_err(|e| failed(&e))
}

/// The names of the world's resources that block systems declare, in the world's order.
fn resources(runtime: &Runtime) -> Vec<String> {
    let world = runtime.world();
    let Ok(parts) = world.part_hashes() else {
        return vec![];
    };
    parts
        .into_keys()
        .filter(|name| world.has_part::<Resource>(name))
        .collect()
}

impl ProjectShow {
    /// The project at tick 0.
    fn fresh(&self) -> Runtime {
        // `new` started it once with these scripts, and a start depends on nothing else.
        let scripts = (self.scripts)().expect("the scripts made the project start before");
        Runtime::new(&self.project, scripts, self.seed).expect("the project started before")
    }
}

impl Show for ProjectShow {
    type Game = Played;

    fn start(&mut self) -> Played {
        self.forget();
        Played::new(self.fresh())
    }

    /// The player sends an input when a key changes, and a replay holds each tick's actions, so the
    /// held ones go into it at each tick.
    fn replay(&self, inputs: &BTreeMap<u64, Vec<Input>>, ticks: u64) -> Option<Taped> {
        let write = || {
            let runtime = self.fresh();
            let header = runtime.header();
            let mut recorder = Recorder::new(Tape(runtime), header, EVERY);
            let mut held: BTreeMap<u32, Actions> = BTreeMap::new();
            if ticks > 0
                && let Some(seat) = self.sit()
            {
                recorder.input(seat).map_err(|e| e.to_string())?;
            }
            for tick in 0..ticks {
                for input in inputs.get(&tick).into_iter().flatten() {
                    match input {
                        Input::Actions(actions) => {
                            held.insert(actions.player, actions.clone());
                        }
                        Input::Seat(seat) => {
                            held.remove(&seat.seat);
                            recorder.input(input.clone()).map_err(|e| e.to_string())?;
                        }
                    }
                }
                for actions in held.values() {
                    let input = actions.clone().into();
                    recorder.input(input).map_err(|e| e.to_string())?;
                }
                recorder.advance(1)?;
            }
            let (replay, game) = recorder.finish()?;
            Ok((replay.to_bytes()?, game.world().hash()?))
        };
        Some(write())
    }

    fn sit(&self) -> Option<Input> {
        let role = self.project.roles.first()?;
        Some(Input::Seat(Seat {
            seat: 0,
            role: Some(role.name.clone()),
        }))
    }

    fn seat(&mut self, player: Option<u32>, role: Option<&str>) {
        self.viewer = player;
        self.role = role.map(str::to_owned);
    }

    fn forget(&mut self) {
        self.puppets.clear();
        self.heard.clear();
        self.events.clear();
    }

    fn heard(&mut self) -> Vec<Cue> {
        std::mem::take(&mut self.heard)
    }

    fn see(&mut self, runtime: &Played) -> Vec<Seen> {
        self.see_shown(runtime, &BTreeMap::new())
    }

    fn see_shown(&mut self, runtime: &Played, shown: &BTreeMap<Entity, Place>) -> Vec<Seen> {
        let runtime = runtime.runtime();
        self.listen(runtime);
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let focus = self.focus(runtime);
        let mut seen = vec![];
        // By each body that `seen` draws: its placement, and where it goes.
        let mut moving = vec![];
        for body in &self.project.bodies {
            let Some(entity) = runtime.entity(&body.placement) else {
                continue;
            };
            let Some(at) = physics.transform(entity) else {
                continue;
            };
            let is_focus = focus == Some(entity);
            let color = match (is_focus, body.motion) {
                (true, _) => FOCUS,
                (false, Motion::Static) => STILL,
                (false, Motion::Dynamic) => MOVING,
            };
            let thing = Thing {
                shape: shape(body.shape),
                at,
                color,
                squares: true,
                material: Material::PLAIN,
                glow: 0.0,
            };
            moving.push((
                body.placement.clone(),
                physics.velocity(entity).unwrap_or(Vec3::ZERO),
            ));
            let mut one = Seen::thing(entity, 0, thing);
            one.is_focus = is_focus;
            seen.push(one);
        }
        // A placement without a body is drawn where it was placed, when a figure draws it.
        let placements: Vec<_> = (self.project.game.scenes.iter())
            .flat_map(|scene| &scene.placements)
            .zip(runtime.placements().iter().copied())
            .map(|(p, entity)| (entity, p.clone()))
            .collect();
        for (entity, placement) in placements {
            if seen.iter().any(|one| one.key.0 == entity) {
                continue;
            }
            let Some(at) = place(runtime, entity, placement.position, placement.rotation) else {
                continue;
            };
            let named = match &placement.instance {
                Some(instance) => Named::Instance(instance),
                None => Named::Controller(&placement.controller),
            };
            let posed = self.posed(runtime, entity, named, at, Vec3::ZERO);
            let Some((figure, rotation)) = posed else {
                continue;
            };
            let at = Transform { rotation, ..at };
            let is_focus = focus == Some(entity);
            let thing = Thing {
                shape: kepler_render::Shape::Sphere { radius: MARK },
                at,
                color: if is_focus { FOCUS } else { STILL },
                squares: false,
                material: Material::PLAIN,
                glow: 0.0,
            };
            let mut one = Seen::thing(entity, 0, thing);
            one.is_focus = is_focus;
            one.figure = Some(figure);
            seen.push(one);
        }
        // What the camera follows may have no body: a mark shows where it is, and the camera
        // follows the mark.
        if let Some(entity) = focus
            && !seen.iter().any(|one| one.is_focus)
            && let Some(at) = self.placed(runtime, entity)
        {
            let thing = Thing {
                shape: kepler_render::Shape::Sphere { radius: MARK },
                at,
                color: FOCUS,
                squares: false,
                material: Material::PLAIN,
                glow: 0.0,
            };
            let mut one = Seen::thing(entity, 0, thing);
            one.is_focus = true;
            seen.push(one);
        }
        // `seen` begins with the bodies, in the order of `moving`.
        for (one, (placement, velocity)) in seen.iter_mut().zip(moving) {
            let entity = one.key.0;
            // Another one that is shown where the server had it goes and turns as it moves there,
            // and not as the prediction moves it.
            let elsewhere = shown.get(&entity).filter(|_| !one.is_focus);
            let (at, velocity) = match elsewhere {
                Some(place) => {
                    let at = Transform {
                        position: place.at,
                        ..one.thing.at
                    };
                    (at, shown_velocity(place.per_tick))
                }
                None => (one.thing.at, velocity),
            };
            let named = Named::Instance(&placement);
            if let Some((figure, rotation)) = self.posed(runtime, entity, named, at, velocity) {
                one.thing.at.rotation = rotation;
                one.figure = Some(figure);
            }
        }
        self.mark(runtime, &mut seen);
        let framed = self.framed(runtime);
        for one in &mut seen {
            one.framed = one.key.1 == 0 && framed.contains(&one.key.0);
        }
        if let Some(models) = &self.models {
            seen.extend(region::seen(&self.project, models, runtime.world().tick()));
        }
        seen
    }

    fn places(&self, runtime: &Played) -> BTreeMap<Entity, Vec3> {
        let runtime = runtime.runtime();
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let mut places: BTreeMap<Entity, Vec3> = self
            .project
            .bodies
            .iter()
            .filter_map(|body| {
                let entity = runtime.entity(&body.placement)?;
                Some((entity, physics.transform(entity)?.position))
            })
            .collect();
        if let Some(entity) = self.focus(runtime)
            && !places.contains_key(&entity)
            && let Some(at) = self.placed(runtime, entity)
        {
            places.insert(entity, at.position);
        }
        places
    }

    fn emitters(&self, played: &Played) -> BTreeMap<Entity, Vec3> {
        let mut emitters = self.places(played);
        let runtime = played.runtime();
        let placements = (self.project.game.scenes.iter()).flat_map(|scene| &scene.placements);
        for (placement, &entity) in placements.zip(runtime.placements()) {
            if let std::collections::btree_map::Entry::Vacant(slot) = emitters.entry(entity)
                && let Some(at) = place(runtime, entity, placement.position, placement.rotation)
            {
                slot.insert(at.position);
            }
        }
        emitters
    }

    fn status(&self, runtime: &Played) -> String {
        let runtime = runtime.runtime();
        let session = runtime.session();
        // The window adds the tick.
        let mut status = runtime.name().to_owned();
        if session.resets > 0 {
            status.push_str(&format!(" | started again {}", session.resets));
        }
        status
    }

    fn result(&self, runtime: &Played) -> Option<String> {
        let runtime = runtime.runtime();
        runtime.session().outcome.map(|outcome| outcome.label)
    }

    fn values(&self, runtime: &Played) -> Values {
        let runtime = runtime.runtime();
        let mut values = self.common_values(runtime);
        if let Some((entity, placement)) = self.own(runtime) {
            self.facts
                .show(runtime.world(), entity, placement, &mut values);
        }
        values
    }
}

/// Physics is in `f32`, and so is the picture.
#[expect(
    clippy::cast_possible_truncation,
    reason = "sizes of a body, in metres"
)]
fn shape(shape: Shape) -> kepler_render::Shape {
    match shape {
        Shape::Sphere { radius } => kepler_render::Shape::Sphere {
            radius: radius as f32,
        },
        Shape::Box { half } => kepler_render::Shape::Box {
            half: Vec3::new(half[0] as f32, half[1] as f32, half[2] as f32),
        },
        Shape::Capsule { length, radius } => kepler_render::Shape::Capsule {
            half: (length / 2.0) as f32,
            radius: radius as f32,
        },
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::disk::{cook_folder, cooked, open_with};
    use super::*;
    use kepler_content::Disk;
    use std::path::{Path, PathBuf};

    const SEED: u64 = 3;

    /// The neutral project of the runtime's tests: bodies, and a block that moves an offset by one
    /// each tick. With `Score`, it ends a round when the offset reaches 20.
    fn folder() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../crates/sim/runtime/tests/project")
    }

    pub(crate) fn show(scoring: bool) -> ProjectShow {
        let mut project =
            kepler_project::load(&folder()).unwrap_or_else(|problems| panic!("{problems:#?}"));
        if scoring {
            project.blocks[0].systems.push("Score".into());
            project.tick.push(kepler_project::SystemRef {
                block: "drift".into(),
                system: "Score".into(),
            });
            project.order.push(kepler_project::Step::System(1));
        }
        let scripts: Scripts = Box::new(|| {
            let script =
                Script::native(kepler_runtime_test_drift::SCRIPT).map_err(|e| e.to_string())?;
            Ok(BTreeMap::from([("drift".to_owned(), (script, 1))]))
        });
        ProjectShow::new(project, scripts, SEED).unwrap()
    }

    fn texts(shown: &kepler_ui::Shown) -> Vec<String> {
        match &shown.content {
            kepler_ui::ShownContent::Boxes { children, .. } => {
                children.iter().flat_map(texts).collect()
            }
            kepler_ui::ShownContent::Text { text, .. } => vec![text.clone()],
            _ => vec![],
        }
    }

    /// A screen names the block's resource as the runtime does, with no map for this project.
    #[test]
    fn a_screen_reads_a_resource_of_the_runtime_by_its_name() {
        let mut show = show(false);
        let (numbers, _) = show.names();
        assert!(numbers.iter().any(|n| n == "drift.offset"), "{numbers:?}");
        let text =
            r#"{"kind": "Screen", "name": "Hud", "root": {"text": "Offset {drift.offset}"}}"#;
        let screen = show.screens(&[("ui/hud.json", text)]).unwrap().remove(0);
        let mut runtime = show.start();
        // Nothing wrote it yet, so the screen has no value.
        assert_eq!(
            texts(&screen.show(&show.values(&runtime)).unwrap()),
            ["Offset -"]
        );
        for _ in 0..5 {
            runtime.tick().unwrap();
        }
        assert_eq!(
            texts(&screen.show(&show.values(&runtime)).unwrap()),
            ["Offset 5"]
        );
    }

    #[test]
    fn a_screen_that_names_no_resource_is_refused() {
        let show = show(false);
        let text = r#"{"kind": "Screen", "name": "Hud", "root": {"text": "{nothing_here}"}}"#;
        let refused = show.screens(&[("ui/hud.json", text)]).unwrap_err();
        assert!(refused.contains("nothing_here"), "{refused}");
    }

    /// A copy of the test project where `thing-1` has an Energy with an upper bound, a tag and an
    /// ability with a cost and a cooldown.
    fn owned(name: &str) -> PathBuf {
        let folder = copy(name, "blocks/drift/drift.wasm");
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap();
        let text = text.replacen("  - controller: Thing\n", "  - controller: Dasher\n", 1);
        let more = "
---
kind: TagRegistry
tags: [{tag: State.Able}, {tag: State.Held}, {tag: State.Held.Fast}, {tag: Cooldown.Dash}]
---
kind: AttributeSet
name: EnergySet
attributes:
  - {name: MaxEnergy, defaultBaseValue: 50}
  - {name: Energy, defaultBaseValue: 50, min: 0, max: MaxEnergy}
---
kind: GameplayEffect
name: DashCost
durationPolicy: Instant
modifiers: [{attribute: Energy, operation: Add, magnitude: {type: ScalableFloat, value: -30}}]
---
kind: GameplayEffect
name: DashCooldown
durationPolicy: HasDuration
duration: {type: ScalableFloat, value: 2}
grantedTags: [Cooldown.Dash]
---
kind: GameplayEffect
name: Hold
durationPolicy: Infinite
grantedTags: [State.Held.Fast]
---
kind: Ability
name: Dash
activationRequiredTags: [State.Able]
activationBlockedTags: [State.Held]
cost: DashCost
cooldown: DashCooldown
tasks: [{type: WaitDelay, params: {duration: 0.5}}]
---
kind: Controller
name: Dasher
attributeSets: [{name: ThingSet}, {name: EnergySet}]
abilities: [{abilityClass: Dash, level: 1}]
ownedTags: [State.Able]
";
        std::fs::write(&field, format!("{text}{more}")).unwrap();
        folder
    }

    /// The flags of `own/Dash` that hold.
    fn dash(values: &Values) -> Vec<&'static str> {
        ["active", "cooling", "blocked", "short", "ready"]
            .into_iter()
            .filter(|state| values.flag(&format!("own/Dash/{state}")))
            .collect()
    }

    /// A screen shows the attributes, the tags and the abilities of what the seat's role controls.
    #[test]
    fn a_screen_shows_the_own_entity() {
        let folder = owned("own");
        let mut show = show_of(&folder);
        let text = r#"{"kind": "Screen", "name": "Hud", "root": {"children": [
            {"text": "{own/Energy} of {own/Energy/max}"},
            {"text": "in {own/Dash/cooldown:1} s", "when": "own/Dash/cooling"},
            {"text": "able", "when": "own/State.Able"},
            {"text": "mine", "when": "own"}]}}"#;
        let screen = show.screens(&[("ui/hud.json", text)]).unwrap().remove(0);
        let shown =
            |show: &ProjectShow, game: &Played| texts(&screen.show(&show.values(game)).unwrap());
        let mut game = show.start();
        let own = game.runtime().entity("thing-1").unwrap();
        assert_eq!(shown(&show, &game), ["50 of 50", "able", "mine"]);
        let values = show.values(&game);
        assert_eq!(dash(&values), ["ready"]);
        assert_eq!(values.number("own/Dash/cooldown"), Some(0.0));
        assert_eq!(values.number("own/Dash/cooled"), Some(1.0));
        assert_eq!(values.number("own/MaxEnergy/max"), None, "it has no bound");

        kepler_ugas::activate_by_name(
            game.world_mut(),
            own,
            kepler_ugas::AbilityId::of("Dash"),
            None,
        )
        .unwrap();
        let values = show.values(&game);
        assert_eq!(dash(&values), ["active"]);
        assert_eq!(values.number("own/Energy"), Some(20.0));
        for _ in 0..60 {
            game.tick().unwrap();
        }
        assert_eq!(
            shown(&show, &game),
            ["20 of 50", "in 1.0 s", "able", "mine"]
        );
        let values = show.values(&game);
        assert_eq!(dash(&values), ["cooling"]);
        let cooled = values.number("own/Dash/cooled").unwrap();
        assert!((cooled - 0.5).abs() < 0.02, "{cooled}");
        for _ in 0..62 {
            game.tick().unwrap();
        }
        assert_eq!(dash(&show.values(&game)), ["short"], "20 is less than 30");
        let hold = kepler_ugas::EffectSpec::new(kepler_ugas::EffectId::of("Hold"));
        kepler_ugas::apply(game.world_mut(), own, hold).unwrap();
        let values = show.values(&game);
        assert_eq!(dash(&values), ["blocked"]);
        assert!(values.flag("own/State.Held"), "a tag below it counts");

        // Who watches, or has a role that controls nothing, has no own entity.
        for (player, role) in [(None, None), (Some(2), Some("watcher"))] {
            show.seat(player, role);
            assert_eq!(shown(&show, &game), ["- of -"], "{role:?}");
            assert_eq!(dash(&show.values(&game)), [""; 0]);
        }
        show.seat(Some(0), Some("pilot"));
        assert_eq!(shown(&show, &game), ["20 of 50", "able", "mine"]);
        // An own entity without the attribute and the ability.
        show.project.roles[1].controls.push("thing-2".into());
        show.seat(Some(1), Some("helper"));
        assert_eq!(shown(&show, &game), ["- of -", "mine"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The flags of an ability are those of all its grants: one that runs counts before the others,
    /// and one that the entity can pay for before those that cost too much.
    #[test]
    fn a_screen_shows_every_grant_of_an_ability() {
        use kepler_ugas::content::AbilityGrant;
        let folder = owned("grants");
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap();
        // Level 1 costs 60, more than the 50 that it has. Level 2 costs 30.
        let cost = "{type: ScalableFloat, value: -30}";
        assert!(text.contains(cost));
        let scaled = "{type: ScalableFloat, value: -30, curveInput: Level, curve: DashPrice}";
        let curve = "
---
kind: Curve
name: DashPrice
points: [{in: 1, out: 2}, {in: 2, out: 1}]
";
        std::fs::write(&field, text.replace(cost, scaled) + curve).unwrap();
        let mut show = show_of(&folder);
        let mut game = show.start();
        let own = game.runtime().entity("thing-1").unwrap();
        assert_eq!(dash(&show.values(&game)), ["short"]);

        let second = AbilityGrant {
            level: std::num::NonZeroU32::new(2).unwrap(),
            ..AbilityGrant::new(kepler_ugas::AbilityId::of("Dash"))
        };
        let second = kepler_ugas::grant(game.world_mut(), own, second).unwrap();
        assert_eq!(dash(&show.values(&game)), ["ready"], "the second is paid");

        kepler_ugas::activate(game.world_mut(), own, second, None).unwrap();
        let values = show.values(&game);
        assert_eq!(dash(&values), ["active"], "the first is idle");
        assert_eq!(values.number("own/Energy"), Some(20.0));
        for _ in 0..60 {
            game.tick().unwrap();
        }
        assert_eq!(dash(&show.values(&game)), ["cooling"]);
        for _ in 0..62 {
            game.tick().unwrap();
        }
        assert_eq!(dash(&show.values(&game)), ["short"], "20 pays for neither");
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A name that the documents lack is refused as the screen is read.
    #[test]
    fn a_screen_that_names_nothing_of_the_own_entity_is_refused() {
        let folder = owned("own-wrong");
        let show = show_of(&folder);
        let wrong = [
            ("text", "{own/Energie}"),
            ("text", "{own/Energy/least}"),
            ("text", "{own/MaxEnergy/max}"),
            ("when", "own/State.Gone"),
            ("when", "own/Dash/gone"),
        ];
        for (key, name) in wrong {
            let text = if key == "text" { name } else { "a" };
            let when = if key == "when" { name } else { "own" };
            let root = format!(r#"{{"text": "{text}", "when": "{when}"}}"#);
            let text = format!(r#"{{"kind": "Screen", "name": "Hud", "root": {root}}}"#);
            let refused = show.screens(&[("ui/hud.json", &text)]).unwrap_err();
            let name = name.trim_matches(['{', '}']);
            assert!(refused.contains(name), "{refused}");
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A region that a figure names is drawn by its model, from one side to the other.
    #[test]
    fn a_figure_draws_a_region_at_its_size() {
        let folder = figured("region");
        let figures = folder.join("figures.toml");
        let text = std::fs::read_to_string(&figures).unwrap();
        // The octahedron goes from -0.5 to 0.5, so twice as big it fills the region.
        let more = "[[figure]]\nregion = \"Warm\"\nmodel = \"models/thing.gltf\"\nscale = 2\n";
        std::fs::write(&figures, format!("{text}\n{more}")).unwrap();
        let mut show = show_of(&folder);
        let runtime = show.start();
        let seen = show.see(&runtime);
        let regions: Vec<_> = (seen.iter())
            .filter(|one| !runtime.world().contains(one.key.0))
            .collect();
        let [region] = regions[..] else {
            panic!("{} regions", regions.len());
        };
        assert_eq!(region.thing.at.position, Vec3::new(4.0, 0.0, 0.0));
        let posed = region.figure.as_ref().unwrap();
        let drawn = posed.figures(region.thing.at, 1.0)[0].skinned();
        let most = drawn.positions.iter().fold([0.0_f32; 3], |most, p| {
            [most[0].max(p.x), most[1].max(p.y), most[2].max(p.z)]
        });
        // `skinned` gives the vertices of the model, which `scale` makes bigger.
        assert_eq!(most.map(|x| x * drawn.scale), [1.0, 50.0, 1.0]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The marks of the figure map are shown with each entity that they name, whoever watches: a
    /// screen with the values of that entity, and a model that stays upright.
    #[test]
    fn a_mark_is_shown_with_each_entity_that_it_names() {
        let folder = owned("marks");
        for (file, text) in [
            ("models/thing.gltf", OCTAHEDRON),
            (
                "figures.toml",
                "[[mark]]\ncontroller = \"Dasher\"\nscreen = \"ui/over.json\"\noffset = [0, 2, 0]\n\
                 [[mark]]\ninstance = \"thing-2\"\nscreen = \"ui/over.json\"\n\
                 [[mark]]\ntag = \"State.Able\"\nmodel = \"models/thing.gltf\"\nscale = 3\n\
                 offset = [0, -1, 0]\n",
            ),
            (
                "ui/over.json",
                r#"{"kind": "Screen", "name": "Over", "root": {"children": [
                    {"text": "{own/instance} {own/Energy}"},
                    {"text": "able", "when": "own/State.Able"}]}}"#,
            ),
        ] {
            let file = folder.join(file);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, text).unwrap();
        }
        let manifest = folder.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let look =
            "\n[presentation]\nmodels = [\"models\"]\nfigures = \"figures.toml\"\n\n[[roles]]";
        std::fs::write(&manifest, text.replacen("\n[[roles]]", look, 1)).unwrap();

        let mut show = show_of(&folder).with_marks(&Disk, &folder).unwrap();
        let mut game = show.start();
        game.tick().unwrap();
        let one = game.runtime().entity("thing-1").unwrap();
        let two = game.runtime().entity("thing-2").unwrap();
        for player in [Some(0), None] {
            show.seat(player, None);
            let seen = show.see(&game);
            let over: Vec<_> = (seen.iter())
                .flat_map(|s| s.tags.iter().map(move |t| (s.key.0, t.at, texts(&t.shown))))
                .collect();
            let (up, here) = (Vec3::new(0.0, 2.0, 0.0), Vec3::ZERO);
            let texts = |all: &[&str]| all.iter().map(|t| (*t).to_owned()).collect::<Vec<_>>();
            assert_eq!(
                over,
                [
                    (one, up, texts(&["thing-1 50", "able"])),
                    (two, here, texts(&["thing-2 -"])),
                ],
                "{player:?}"
            );
            let marks: Vec<_> = seen.iter().filter(|s| s.key.1 > 0).collect();
            let [mark] = marks[..] else {
                panic!("{} models", marks.len());
            };
            assert_eq!(mark.key.0, one);
            let body = seen.iter().find(|s| s.key == (one, 0)).unwrap();
            assert_eq!(mark.thing.at.position, body.thing.at.position);
            assert_eq!(mark.thing.at.rotation, Quat::IDENTITY);
            let posed = mark.figure.as_ref().unwrap();
            assert_eq!(
                (posed.scale, posed.offset),
                (3.0, Vec3::new(0.0, -1.0, 0.0))
            );
        }

        let over = folder.join("ui/over.json");
        let text = std::fs::read_to_string(&over).unwrap();
        std::fs::write(&over, text.replace("own/Energy", "own/Enrgy")).unwrap();
        let refused = show_of(&folder).with_marks(&Disk, &folder).err().unwrap();
        assert!(
            refused.contains("ui/over.json#/root/children/0/text") && refused.contains("own/Enrgy"),
            "{refused}"
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// Each body is drawn where physics has it, and the camera follows what the first role controls.
    #[test]
    fn each_body_is_drawn_where_it_is() {
        let mut show = show(false);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        assert_eq!(seen.len(), show.project.bodies.len());
        let controlled = runtime.runtime().entity("thing-1").unwrap();
        let focus: Vec<_> = seen
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [controlled]);
        let places = show.places(&runtime);
        for one in &seen {
            assert_eq!(places[&one.key.0], one.thing.at.position);
        }
        let floor = runtime.runtime().entity("floor").unwrap();
        let floor = seen.iter().find(|s| s.key.0 == floor).unwrap();
        assert_eq!(
            floor.thing.shape,
            kepler_render::Shape::Box {
                half: Vec3::new(20.0, 1.0, 20.0)
            }
        );
        assert_eq!(floor.thing.color, STILL);
        let pushed = runtime.runtime().entity("thing-2").unwrap();
        let pushed = seen.iter().find(|s| s.key.0 == pushed).unwrap();
        assert_eq!(pushed.thing.color, MOVING);
    }

    /// The camera follows what the seat's role controls, and nothing for a role that the project
    /// lacks.
    #[test]
    fn the_camera_follows_what_the_seat_controls() {
        let mut show = show(false);
        show.project.roles[1].controls.push("thing-2".into());
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let focus = |show: &mut ProjectShow| -> Vec<Entity> {
            let seen = show.see(&runtime);
            seen.iter()
                .filter(|s| s.is_focus)
                .map(|s| s.key.0)
                .collect()
        };
        let entity = |name| runtime.runtime().entity(name).unwrap();
        assert_eq!(focus(&mut show), [entity("thing-1")], "the first role's");
        show.seat(Some(2), Some("helper"));
        assert_eq!(focus(&mut show), [entity("thing-2")]);
        show.seat(Some(1), Some("pilot"));
        assert_eq!(focus(&mut show), [entity("thing-1")]);
        show.seat(Some(3), Some("nobody"));
        assert_eq!(focus(&mut show), []);
    }

    /// A role that controls two bodies gives the camera one focus: the first body of the project.
    #[test]
    fn one_focus_when_a_role_controls_two_bodies() {
        let mut show = show(false);
        show.project.roles[0].controls.push("thing-2".into());
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let focus: Vec<_> = seen
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [runtime.runtime().entity("thing-1").unwrap()]);
        let second = runtime.runtime().entity("thing-2").unwrap();
        let second = seen.iter().find(|s| s.key.0 == second).unwrap();
        assert_eq!(second.thing.color, MOVING);
    }

    /// The project's first camera names what it follows, and that is the focus.
    #[test]
    fn the_camera_follows_what_its_rig_names() {
        let mut show = show(false);
        show.project.cameras.push(kepler_project::Camera {
            name: "watch".into(),
            follow: Some("thing-2".into()),
            frame: None,
            position: [0.0, 6.0, -10.0],
            rotation: [0.0; 3],
            turns: kepler_project::Turns::All,
            zoom: 1.0,
            controls: vec![],
        });
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let focus: Vec<_> = show
            .see(&runtime)
            .iter()
            .filter(|s| s.is_focus)
            .map(|s| s.key.0)
            .collect();
        assert_eq!(focus, [runtime.runtime().entity("thing-2").unwrap()]);
    }

    /// A camera may follow a placement that has no body: the focus is a mark where the placement
    /// is, not the origin.
    #[test]
    fn the_camera_follows_a_placement_without_a_body() {
        let mut show = show(false);
        show.project
            .bodies
            .retain(|body| body.placement != "thing-2");
        show.project.cameras.push(kepler_project::Camera {
            name: "watch".into(),
            follow: Some("thing-2".into()),
            frame: None,
            position: [0.0, 6.0, -10.0],
            rotation: [0.0; 3],
            turns: kepler_project::Turns::All,
            zoom: 1.0,
            controls: vec![],
        });
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let focus: Vec<_> = seen.iter().filter(|s| s.is_focus).collect();
        assert_eq!(focus.len(), 1);
        let thing_2 = runtime.runtime().entity("thing-2").unwrap();
        assert_eq!(focus[0].key.0, thing_2);
        assert_eq!(focus[0].thing.at.position, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(show.places(&runtime)[&thing_2], Vec3::new(2.0, 0.0, 0.0));
    }

    /// A camera that frames a controller keeps each entity that it drives in the picture, and one
    /// that frames an instance only that one. The player hands their places to the camera.
    #[test]
    fn the_camera_frames_what_its_rig_names() {
        use crate::{player::Player, show::Controls};
        let framing = |names: &[&str]| kepler_project::Camera {
            name: "all".into(),
            follow: None,
            frame: Some(kepler_project::Frame {
                names: names.iter().map(|n| (*n).to_owned()).collect(),
                distance: [2.0, 100.0],
                margin: 1.0,
            }),
            position: [0.0, 6.0, -10.0],
            rotation: [0.0; 3],
            turns: kepler_project::Turns::All,
            zoom: 1.0,
            controls: vec![],
        };
        let framed = |names: &[&str]| {
            let mut show = show(false);
            show.project.cameras.push(framing(names));
            let mut runtime = show.start();
            runtime.tick().unwrap();
            let seen = show.see(&runtime);
            let framed = seen.iter().filter(|s| s.framed).map(|s| s.key.0);
            let names = ["thing-1", "thing-2", "floor"];
            let runtime = runtime.runtime();
            let name = |e| names.into_iter().find(|n| runtime.entity(n) == Some(e));
            framed.map(|e| name(e).unwrap()).collect::<Vec<_>>()
        };
        assert_eq!(framed(&["Thing"]), ["thing-1", "thing-2", "floor"]);
        assert_eq!(framed(&["thing-2", "floor"]), ["thing-2", "floor"]);
        assert_eq!(framed(&[]), Vec::<&str>::new());
        let mut show = show(false);
        show.project.cameras.push(framing(&["thing-1", "thing-2"]));
        let mut drive = crate::drive::Drive::new(&show.project);
        let player = Player::new(show);
        let picture = player.picture();
        assert_eq!(picture.framed.len(), 2, "{picture:?}");
        picture.aim(&mut drive, std::time::Duration::MAX);
        let (a, b) = (picture.framed[0], picture.framed[1]);
        let view = drive.view();
        assert!((view.target - a.lerp(b, 0.5)).length() < 1e-4, "{view:?}");
    }

    /// `open` reads the project, then the code of its blocks, and says what keeps it from starting.
    #[test]
    fn open_says_why_a_project_cant_be_shown() {
        let missing = folder().join("no-such-project");
        let Err(said) = open(&missing, SEED) else {
            panic!("a folder without a project opened");
        };
        assert!(said.contains("no-such-project"), "{said}");
        // The test project's module is empty: the loader only checks that it is there.
        let Err(said) = open(&folder(), SEED) else {
            panic!("an empty module started");
        };
        assert!(said.starts_with("the code of the block `drift`"), "{said}");
    }

    /// A copy of the test project in a new folder named by `name`, whose block's code is at `code`.
    fn copy(name: &str, code: &str) -> PathBuf {
        fn copy_all(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let to = to.join(entry.file_name());
                if entry.file_type().unwrap().is_dir() {
                    copy_all(&entry.path(), &to);
                } else {
                    std::fs::copy(entry.path(), to).unwrap();
                }
            }
        }
        let to = std::env::temp_dir().join(format!("kepler-open-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&to);
        copy_all(&folder(), &to);
        let manifest = to.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replace("blocks/drift/drift.wasm", code);
        std::fs::write(&manifest, text).unwrap();
        to
    }

    /// Only `var` names these variables.
    fn vars(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<std::ffi::OsString> + use<> {
        let set: BTreeMap<String, String> = set
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |name| set.get(name).map(Into::into)
    }

    /// Each file under `folder`, by its path from `root` with `/` in between.
    fn files_of(root: &Path, folder: &Path, into: &mut BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                files_of(root, &path, into);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy();
                into.insert(name.replace('\\', "/"), std::fs::read(&path).unwrap());
            }
        }
    }

    /// A project in memory, as a web page fetches it, plays as it does from its folder. A block
    /// whose code is a script crate brings its module in `cooked/`, as a browser can't cook.
    #[test]
    fn a_project_in_memory_plays_as_from_its_folder() {
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("in-memory", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), &wasm).unwrap();
        let (mut disk, _, _) = open(&project, SEED).unwrap();
        let mut files = BTreeMap::new();
        files_of(&project, &project, &mut files);
        let _ = std::fs::remove_dir_all(&project);
        // The same code, as a crate that the page can't cook.
        files.remove("blocks/drift/drift.wasm");
        let manifest = String::from_utf8(files["project.toml"].clone()).unwrap();
        let manifest = manifest.replace(
            "blocks/drift/drift.wasm",
            "blocks/drift/systems/drift/Cargo.toml",
        );
        files.insert("project.toml".into(), manifest.into_bytes());
        let lacking = kepler_content::Memory::new(files.clone()).unwrap();
        let Err(said) = open_in(&lacking, Path::new(""), SEED) else {
            panic!("a crate played without its cooked module");
        };
        assert!(said.contains("cooked/drift.wasm"), "{said}");
        files.insert("cooked/drift.wasm".into(), wasm);
        let memory = kepler_content::Memory::new(files).unwrap();
        let (mut shown, _, _) = open_in(&memory, Path::new(""), SEED).unwrap();
        let (mut disk, mut memory) = (disk.start(), shown.start());
        for tick in 0..60 {
            disk.tick().unwrap();
            memory.tick().unwrap();
            let hash = |game: &Played| game.world().hash().unwrap();
            assert_eq!(hash(&memory), hash(&disk), "tick {tick}");
        }
    }

    /// The player cooks where `kepler play` does: in `KEPLER_CACHE`, else in the user's cache
    /// folder, never in a relative one, and in a folder of its own for each project.
    #[test]
    fn a_project_cooks_in_the_cache_folder() {
        let project = folder();
        let named = |set: &[(&str, &str)]| cook_folder(&project, &vars(set));
        let cache = named(&[("KEPLER_CACHE", "/cache"), ("HOME", "/home/me")]).unwrap();
        assert!(cache.starts_with("/cache/cooked"), "{}", cache.display());
        let other = cook_folder(&project.join("input"), &vars(&[("KEPLER_CACHE", "/cache")]));
        assert_ne!(other.unwrap(), cache, "each project cooks apart");
        if !cfg!(windows) {
            let home = named(&[("KEPLER_CACHE", "cache"), ("HOME", "/home/me")]).unwrap();
            assert!(home.starts_with("/home/me/.cache/kepler/cooked"));
            let xdg = named(&[("XDG_CACHE_HOME", "/xdg"), ("HOME", "/home/me")]).unwrap();
            assert!(xdg.starts_with("/xdg/kepler/cooked"));
            let empty = named(&[("XDG_CACHE_HOME", ""), ("HOME", "/home/me")]).unwrap();
            assert!(empty.starts_with("/home/me/.cache/kepler"));
        }
        let none = named(&[]).unwrap_err();
        assert!(none.contains("KEPLER_CACHE"), "{none}");
        let missing = project.join("no-such-project");
        let gone = cook_folder(&missing, &vars(&[("KEPLER_CACHE", "/cache")])).unwrap_err();
        assert!(gone.contains("no-such-project"), "{gone}");
    }

    /// A block whose code is a script crate is cooked, and a crate that doesn't cook is named.
    #[test]
    fn a_block_that_does_not_cook_is_named() {
        let manifest = "blocks/drift/systems/drift/Cargo.toml";
        let project = copy("uncooked", manifest);
        std::fs::write(project.join(manifest), "not a manifest").unwrap();
        let cache = std::env::temp_dir().join(format!("kepler-open-cache-{}", std::process::id()));
        let cache = cache.to_str().unwrap();
        let Err(said) = open_with(&project, SEED, &vars(&[("KEPLER_CACHE", cache)])) else {
            panic!("a broken crate cooked");
        };
        assert!(said.starts_with("the block `drift` doesn't cook"), "{said}");
        let Err(said) = open_with(&project, SEED, &vars(&[])) else {
            panic!("it cooked without a cache folder");
        };
        assert!(said.contains("no cache folder"), "{said}");
    }

    /// `open` gives the project with its code and its screens, ready to play.
    #[test]
    fn a_project_opens_with_its_code_and_screens() {
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("opened", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), wasm).unwrap();
        let manifest = project.join("project.toml");
        let mut text = std::fs::read_to_string(&manifest).unwrap();
        text.push_str("\n[presentation]\nscreens = [\"ui/hud.json\"]\n");
        std::fs::write(&manifest, text).unwrap();
        let screen =
            r#"{"kind": "Screen", "name": "Hud", "root": {"text": "Offset {drift.offset}"}}"#;
        std::fs::create_dir_all(project.join("ui")).unwrap();
        std::fs::write(project.join("ui/hud.json"), screen).unwrap();
        let (mut show, screens, _) = open(&project, SEED).unwrap();
        assert_eq!(screens.len(), 1);
        assert_eq!(show.project().name, "drift-field");
        let mut played = show.start();
        for _ in 0..5 {
            played.tick().unwrap();
        }
        assert_eq!(played.world_mut().tick(), 5);
        assert_eq!(
            texts(&screens[0].show(&show.values(&played)).unwrap()),
            ["Offset 5"]
        );
        // Without its screen, the project says which file is missing.
        std::fs::remove_file(project.join("ui/hud.json")).unwrap();
        let Err(said) = open(&project, SEED) else {
            panic!("a missing screen opened");
        };
        assert!(said.contains("hud.json"), "{said}");
    }

    /// The header of a replay names native code by the hash of its cooked module: the same header
    /// as the wasm sandbox's for the same code, another for other code.
    #[test]
    fn a_replay_names_native_code_as_the_sandbox_does() {
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("native-header", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), &wasm).unwrap();
        let natives = |hash| -> Natives {
            Box::leak(Box::new([(
                "drift",
                kepler_runtime_test_drift::SCRIPT,
                hash,
            )]))
        };
        let (mut sandbox, _, _) = open(&project, SEED).unwrap();
        let sandbox = sandbox.start().runtime().header();
        let header = |natives| {
            let (mut show, _, _) = open_native(&project, SEED, natives).unwrap();
            show.start().runtime().header()
        };
        let hash = xxhash_rust::xxh3::xxh3_64(&wasm);
        assert_eq!(header(natives(hash)), sandbox);
        assert_ne!(header(natives(hash ^ 1)).scripts, sandbox.scripts);
        std::fs::remove_dir_all(&project).unwrap();
    }

    /// A native build plays the same game as the wasm sandbox: the same hash at each tick, over a
    /// few thousand ticks and with a player's input.
    #[test]
    fn native_code_plays_with_the_bits_of_the_cooked_code() {
        const NATIVES: Natives = &[("drift", kepler_runtime_test_drift::SCRIPT, 1)];
        let source = folder().join("blocks/drift/systems/drift/Cargo.toml");
        let cache = std::env::temp_dir().join("kepler-player-cook-drift");
        let wasm = cooked(&source, &cache, "drift").unwrap();
        let project = copy("native", "blocks/drift/drift.wasm");
        std::fs::write(project.join("blocks/drift/drift.wasm"), wasm).unwrap();
        let (mut sandboxed, _, _) = open(&project, SEED).unwrap();
        let (mut native, _, _) = open_native(&project, SEED, NATIVES).unwrap();
        let (mut sandboxed, mut native) = (sandboxed.start(), native.start());
        for tick in 0..3000_u32 {
            if tick % 7 == 0 {
                let push = Actions {
                    player: 0,
                    values: BTreeMap::from([("Push".to_owned(), f64::from(tick % 5))]),
                };
                sandboxed.input(&push.clone().into()).unwrap();
                native.input(&push.into()).unwrap();
            }
            sandboxed.tick().unwrap();
            native.tick().unwrap();
            assert_eq!(
                native.world().hash().unwrap(),
                sandboxed.world().hash().unwrap(),
                "tick {tick}"
            );
        }
        assert!(native.runtime().values("drift.offset").unwrap()[0] > 3000.0);
    }

    /// A block with systems that the native build didn't link can't play.
    #[test]
    fn a_native_build_names_the_block_it_lacks() {
        let Err(said) = open_native(&folder(), SEED, &[]) else {
            panic!("a project opened without its block's code");
        };
        assert!(said.starts_with("the block `drift` has systems"), "{said}");
    }

    /// Each start is the same game at tick 0.
    #[test]
    fn a_start_begins_the_same_game_again() {
        let mut show = show(false);
        let mut first = show.start();
        let hash = first.world().hash().unwrap();
        first.tick().unwrap();
        let again = show.start();
        assert_eq!(again.world().tick(), 0);
        assert_eq!(again.world().hash().unwrap(), hash);
    }

    /// A prediction that rewinds to a state between a press and its release runs the ticks again
    /// with the key down until the release, as they ran the first time: what is held isn't in the
    /// world, so the load doesn't bring it back by itself.
    #[test]
    fn a_rewind_holds_what_was_held_at_its_tick() {
        let push = |value: f64| Actions {
            player: 0,
            values: BTreeMap::from([("Push".to_owned(), value)]),
        };
        let release = Actions {
            player: 0,
            values: BTreeMap::new(),
        };
        let mut show = show(false);
        let mut game = show.start();
        game.tick().unwrap();
        game.input(&push(1.0).into()).unwrap();
        game.tick().unwrap();
        let pressed = game.world().save().unwrap();
        let pressed_at = game.world().tick();
        game.tick().unwrap();
        game.input(&release.clone().into()).unwrap();
        game.tick().unwrap();
        let hashes = |game: &mut Played| -> Vec<u64> {
            (0..3)
                .map(|_| {
                    game.tick().unwrap();
                    game.world().hash().unwrap()
                })
                .collect()
        };
        let first = hashes(&mut game);

        // Back to the tick after the press: the key is still down there.
        game.world_mut().load(&pressed).unwrap();
        assert_eq!(game.world().tick(), pressed_at);
        game.sync();
        assert_eq!(game.held, BTreeMap::from([(0, push(1.0))]));
        game.tick().unwrap();
        game.input(&release.clone().into()).unwrap();
        game.tick().unwrap();
        assert_eq!(game.held, BTreeMap::from([(0, release.clone())]));
        assert_eq!(hashes(&mut game), first);

        // A press after the state that it rewinds to isn't held before it comes again.
        let mut game = show.start();
        game.tick().unwrap();
        let before = game.world().save().unwrap();
        game.input(&push(1.0).into()).unwrap();
        game.tick().unwrap();
        game.world_mut().load(&before).unwrap();
        game.tick().unwrap();
        assert!(game.held.is_empty(), "{:?}", game.held);
    }

    /// A key goes down and up again: the replay has what it did at each tick, as one reads it who
    /// knows nothing of held keys.
    #[test]
    fn a_replay_of_a_project_ends_with_the_same_state() {
        use crate::player::Player;
        use kepler_replay::Replay;
        use std::time::Duration;
        let push = |value: f64| Actions {
            player: 0,
            values: BTreeMap::from([("Push".to_owned(), value)]),
        };
        let mut player = Player::new(show(false));
        let tick = Duration::from_micros(16_667);
        for i in 0..40 {
            match i {
                10 => player.input(vec![push(1.0).into()]),
                25 => player.input(vec![push(0.0).into()]),
                _ => {}
            }
            player.advance(tick).unwrap();
        }
        let bytes = player.replay().unwrap();
        let replay = Replay::<Input>::from_bytes(&bytes).unwrap();
        let fresh = || Tape(show(false).fresh());
        let end = kepler_replay::play(&replay, fresh(), fresh).unwrap();
        assert_eq!(end.world().hash().unwrap(), player.hash().unwrap());
        // The key did something.
        let idle = (0..40).fold(show(false).start(), |mut game, _| {
            game.tick().unwrap();
            game
        });
        assert_ne!(idle.world().hash().unwrap(), player.hash().unwrap());
    }

    /// With no outcome, the show says nothing of one, and its screens see no flag.
    #[test]
    fn the_session_shows_without_an_outcome() {
        let mut show = show(false);
        let runtime = show.start();
        assert_eq!(show.result(&runtime), None);
        let values = show.values(&runtime);
        assert!(!values.flag(OUTCOME));
        assert!(!values.flag(MINE));
        assert_eq!(values.number(kepler_runtime::RESETS), Some(0.0));
        assert_eq!(show.status(&runtime), "drift-field");
    }

    /// `Score` ends a round when the offset reaches 20, with the outcome `reached` for player 0,
    /// and starts again.
    #[test]
    fn the_outcome_and_the_resets_come_from_the_runtime() {
        let mut show = show(true);
        let (numbers, flags) = show.names();
        assert_eq!(
            numbers
                .iter()
                .filter(|n| **n == kepler_runtime::RESETS)
                .count(),
            1,
            "a system declares it too: {numbers:?}"
        );
        assert_eq!(flags, [OUTCOME, MINE, "own"]);
        let mut runtime = show.start();
        for _ in 0..20 {
            runtime.tick().unwrap();
        }
        assert_eq!(show.result(&runtime).as_deref(), Some("reached"));
        let values = show.values(&runtime);
        assert!(values.flag(OUTCOME));
        assert!(
            values.flag(MINE),
            "the outcome is for player 0, who plays here"
        );
        assert_eq!(values.number(kepler_runtime::RESETS), Some(1.0));
        assert_eq!(values.number("drift.offset"), Some(0.0));
        show.seat(Some(1), None);
        let values = show.values(&runtime);
        assert!(values.flag(OUTCOME));
        assert!(!values.flag(MINE), "player 1 didn't reach it");
        show.seat(None, None);
        assert!(!show.values(&runtime).flag(MINE), "nobody's while watching");
        show.seat(Some(0), None);
        assert_eq!(show.status(&runtime), "drift-field | started again 1");
    }

    /// The project in `folder`, with the native code of the test block and the models of its
    /// figure map.
    fn show_of(folder: &Path) -> ProjectShow {
        let project =
            kepler_project::load(folder).unwrap_or_else(|problems| panic!("{problems:#?}"));
        let models = Models::load_in(&Disk, &project, folder).unwrap();
        let scripts: Scripts = Box::new(|| {
            let script =
                Script::native(kepler_runtime_test_drift::SCRIPT).map_err(|e| e.to_string())?;
            Ok(BTreeMap::from([("drift".to_owned(), (script, 1))]))
        });
        ProjectShow::new(project, scripts, SEED)
            .unwrap()
            .with_models(models)
    }

    /// A copy of the test project whose region's effect has a cue, and a sound table for it.
    fn cued(name: &str) -> PathBuf {
        let folder = copy(name, "blocks/drift/drift.wasm");
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap().replace(
            "name: Warmth\ndurationPolicy: Infinite\n",
            "name: Warmth\ndurationPolicy: Infinite\ngameplayCues:\n  - GameplayCue.Field.Warm\n",
        );
        let tags = "kind: TagRegistry\ntags:\n  - tag: GameplayCue.Field.Warm\n    \
                    allowMultiple: false\n---\n";
        std::fs::write(&field, format!("{tags}{text}")).unwrap();
        folder
    }

    /// The box pushed through the region gets its effect and loses it again: each cue is heard
    /// once, from the box, though UGAS keeps an event into the next tick.
    #[test]
    fn a_cue_of_ugas_is_heard_once_from_its_target() {
        let folder = cued("cued");
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        let pushed = runtime.runtime().entity("thing-2").unwrap().to_bits();
        let mut heard = vec![];
        for _ in 0..240 {
            runtime.tick().unwrap();
            show.see(&runtime);
            heard.extend(show.heard());
        }
        let warm = |kind| Cue::new("GameplayCue.Field.Warm", "Warmth", kind).from(pushed);
        assert_eq!(heard, [warm(Kind::Add), warm(Kind::Remove)]);
        // A start forgets what the last game had still to say.
        show.see(&runtime);
        show.start();
        assert!(show.heard().is_empty());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// An octahedron 1 m wide, without a skin: a model of the figure map.
    const OCTAHEDRON: &str = r#"{"asset": {"version": "2.0"}, "scene": 0,
        "scenes": [{"nodes": [0]}], "nodes": [{"mesh": 0}],
        "meshes": [{"primitives": [{"attributes": {"POSITION": 0}, "indices": 1}]}],
        "buffers": [{"byteLength": 120, "uri": "data:application/octet-stream;base64,AAAAPwAAAAAAAAAAAAAAvwAAAAAAAAAAAAAAAAAAAD8AAAAAAAAAAAAAAL8AAAAAAAAAAAAAAAAAAAA/AAAAAAAAAAAAAAC/AAACAAQABAACAAEAAQACAAUABQACAAAABAADAAAAAQADAAQABQADAAEAAAADAAUA"}],
        "bufferViews": [{"buffer": 0, "byteOffset": 0, "byteLength": 72},
            {"buffer": 0, "byteOffset": 72, "byteLength": 48}],
        "accessors": [{"bufferView": 0, "componentType": 5126, "count": 6, "type": "VEC3",
            "min": [-0.5, -0.5, -0.5], "max": [0.5, 0.5, 0.5]},
            {"bufferView": 1, "componentType": 5123, "count": 24, "type": "SCALAR"}]}"#;

    /// A copy of the test project whose things are drawn by a model, with two states.
    fn figured(name: &str) -> PathBuf {
        let folder = copy(name, "blocks/drift/drift.wasm");
        std::fs::create_dir_all(folder.join("models")).unwrap();
        std::fs::write(folder.join("models/thing.gltf"), OCTAHEDRON).unwrap();
        std::fs::write(
            folder.join("figures.toml"),
            "[[figure]]\ncontroller = \"Thing\"\nmodel = \"models/thing.gltf\"\nscale = 2\n\n\
             [figure.clips]\ngoing = [\"go\"]\n",
        )
        .unwrap();
        std::fs::write(
            folder.join("states.toml"),
            "rest = \"resting\"\n[[state]]\nname = \"resting\"\nclips = [\"rest\"]\n\
             [[state]]\nname = \"going\"\nwhen = \"moving\"\nloops = true\n",
        )
        .unwrap();
        let manifest = folder.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replacen(
            "\n[[roles]]",
            "\n[presentation]\nmodels = [\"models\"]\nfigures = \"figures.toml\"\n\
             states = \"states.toml\"\n\n[[roles]]",
            1,
        );
        std::fs::write(&manifest, text).unwrap();
        folder
    }

    /// Each thing is drawn by the model of its controller, at the figure's scale, and the one that
    /// moves plays the state of the sign `moving`, while the still floor rests.
    #[test]
    fn a_figure_draws_a_body_in_the_state_of_how_it_moves() {
        let folder = figured("figured");
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let of = |instance: &str| {
            let entity = runtime.runtime().entity(instance).unwrap();
            seen.iter().find(|s| s.key.0 == entity).unwrap()
        };
        let pushed = of("thing-2").figure.as_ref().expect("a model draws it");
        let states = pushed.character.clips.states();
        assert_eq!(pushed.animator.doing(), states.get("going").unwrap());
        assert_eq!(pushed.scale, 2.0);
        assert!(!pushed.figures(of("thing-2").thing.at, 1.0).is_empty());
        let floor = of("floor").figure.as_ref().expect("a model draws it");
        assert_eq!(floor.animator.doing(), states.rest());
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A copy of [`figured`] drawn by the test model, which has clips, with `figure` and `states` in its
    /// tables. The region takes some `Speed` and gives `State.Warm`.
    fn acted(name: &str, figure: &str, states: &str) -> PathBuf {
        let folder = figured(name);
        for file in ["thing.glb", "other.glb"] {
            std::fs::write(folder.join("models").join(file), kepler_anim::TEST_FIGURE).unwrap();
        }
        let head = "[[figure]]\ncontroller = \"Thing\"\nmodel = \"models/thing.glb\"\n";
        std::fs::write(folder.join("figures.toml"), format!("{head}{figure}")).unwrap();
        let rest = "rest = \"stand\"\n[[state]]\nname = \"stand\"\nclips = [\"idle\"]\n";
        std::fs::write(folder.join("states.toml"), format!("{rest}{states}")).unwrap();
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap();
        let text = text
            .replace(
                "durationPolicy: Infinite\n",
                "durationPolicy: Infinite\ngrantedTags: [State.Warm]\n",
            )
            .replace("      value: 1.0\n", "      value: -0.5\n");
        let tags = "kind: TagRegistry\ntags:\n  - tag: State.Warm\n    allowMultiple: false\n---\n";
        std::fs::write(&field, format!("{tags}{text}")).unwrap();
        folder
    }

    /// The states of `thing-2` in turn, each with the ticks it took, while it crosses the region.
    fn turns(folder: &Path) -> Vec<(String, u32)> {
        let mut show = show_of(folder);
        let mut runtime = show.start();
        let pushed = runtime.runtime().entity("thing-2").unwrap();
        let mut turns: Vec<(String, u32)> = vec![];
        for _ in 0..70 {
            runtime.tick().unwrap();
            let seen = show.see(&runtime);
            let one = seen.iter().find(|s| s.key.0 == pushed).unwrap();
            let posed = one.figure.as_ref().unwrap();
            let name = posed.character.clips.states().name(posed.animator.doing());
            match turns.last_mut() {
                Some((last, ticks)) if last == name => *ticks += 1,
                _ => turns.push((name.to_owned(), 1)),
            }
        }
        turns
    }

    /// A state can come from a loss of an attribute, for a while, and from a tag, while the entity
    /// has it. Neither needs a sign of the engine.
    #[test]
    fn a_state_follows_the_tags_and_attributes_of_the_entity() {
        let hurt = "[[state]]\nname = \"hurt\"\nclips = [\"hit\"]\n\
                    when = { loses = \"Speed\", seconds = 0.1 }\n";
        let warm = "[[state]]\nname = \"warm\"\nclips = [\"cast\"]\n\
                    when = { tags = [\"State.Warm\"] }\n";
        let go = "[[state]]\nname = \"go\"\nclips = [\"walk\"]\nwhen = \"moving\"\n";
        let folder = acted("acted", "", &format!("{hurt}{warm}{go}"));
        let turns_of = turns(&folder);
        let names: Vec<_> = turns_of.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["go", "hurt", "warm", "go"], "{turns_of:?}");
        assert_eq!(turns_of[1].1, 6);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A tag can change the figure of an entity. The new model starts its own clip, and takes
    /// neither the time nor the feet of the old one.
    #[test]
    fn another_figure_starts_afresh() {
        let folder = acted("another", "", "");
        let figures = "[[figure]]\ntag = \"State.Warm\"\nmodel = \"models/other.glb\"\nscale = 2\n\
                       [[figure]]\ntag = \"Look.Plain\"\nmodel = \"models/thing.glb\"\n";
        std::fs::write(folder.join("figures.toml"), figures).unwrap();
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap();
        let text = text
            .replace(
                "  - tag: State.Warm\n",
                "  - tag: Look.Plain\n    allowMultiple: false\n  - tag: State.Warm\n",
            )
            .replace(
                "name: Thing\nattributeSets:\n  - name: ThingSet\n",
                "name: Thing\nattributeSets:\n  - name: ThingSet\nownedTags:\n  - Look.Plain\n",
            );
        std::fs::write(&field, text).unwrap();
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        let pushed = runtime.runtime().entity("thing-2").unwrap();
        // The scale of its figure, and how far its clip is.
        let mut seen = vec![];
        for tick in 1..=70 {
            runtime.tick().unwrap();
            let all = show.see(&runtime);
            let one = all.iter().find(|s| s.key.0 == pushed).unwrap();
            let posed = one.figure.as_ref().unwrap();
            let (model, clips) = (&posed.character.model, &posed.character.clips);
            seen.push((posed.scale, posed.animator.time(model, clips, tick, 0.0).1));
        }
        let _ = std::fs::remove_dir_all(&folder);
        let change = seen.iter().position(|(scale, _)| *scale == 2.0).unwrap();
        assert!(change > 1 && seen[change - 1].1 > 0.0, "{seen:?}");
        assert_eq!(seen[change].1, 0.0);
        assert!(seen[change + 1].1 > 0.0);
    }

    /// A state can come from an ability, while the entity does it.
    #[test]
    fn a_state_follows_an_ability_that_runs() {
        let push = "[[state]]\nname = \"push\"\nclips = [\"cast\"]\nwhen = { runs = \"Shove\" }\n";
        let folder = acted("ability", "", push);
        let field = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&field).unwrap().replace(
            "name: Thing\nattributeSets:\n  - name: ThingSet\n",
            "name: Thing\nattributeSets:\n  - name: ThingSet\n\
             abilities:\n  - abilityClass: Shove\n    inputId: Push\n",
        );
        let shove = "kind: GameplayAbility\nname: Shove\ntasks:\n  - type: WaitDelay\n    \
                     params:\n      duration: 0.1\n---\n";
        std::fs::write(&field, format!("{shove}{text}")).unwrap();
        let mut show = show_of(&folder);
        let mut game = show.start();
        // Only a role that controls something has an input.
        if let Some(seat) = show.sit() {
            game.input(&seat).unwrap();
        }
        let push = Actions {
            player: 0,
            values: BTreeMap::from([("Push".to_owned(), 1.0)]),
        };
        game.input(&push.into()).unwrap();
        let mut doing = vec![];
        for _ in 0..10 {
            game.tick().unwrap();
            let pushes = show.see(&game).into_iter().filter(|one| {
                let posed = one.figure.as_ref().unwrap();
                posed.character.clips.states().name(posed.animator.doing()) == "push"
            });
            // Only who does it.
            let pilot = game.runtime().entity("thing-1").unwrap();
            doing.push(pushes.map(|one| one.key.0 == pilot).collect::<Vec<_>>());
        }
        let _ = std::fs::remove_dir_all(&folder);
        let ticks = doing.iter().filter(|pushes| **pushes == [true]).count();
        assert!((5..=7).contains(&ticks), "{doing:?}");
        assert!(doing[0] == [true] && doing[9].is_empty(), "{doing:?}");
    }

    /// The model stands off the middle of its body, in the space of the model, and faces its way.
    /// Another one that is shown elsewhere faces the way it is shown to go.
    #[test]
    fn a_figure_stands_off_its_body_and_faces_its_way() {
        let figure = "offset = [0, -0.5, 1]\nturns = \"way\"\n";
        let folder = acted("offset", figure, "");
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let pushed = runtime.runtime().entity("thing-2").unwrap();
        let find = |seen: Vec<Seen>| seen.into_iter().find(|s| s.key.0 == pushed).unwrap();
        let near = |a: Vec3, b: Vec3| assert!((a - b).length() < 1e-4, "{a:?} {b:?}");

        let one = find(show.see(&runtime));
        near(one.thing.at.rotation.rotate(Vec3::Z), Vec3::X);
        let drawn = &one.figure.as_ref().unwrap().figures(one.thing.at, 1.0)[0];
        near(
            drawn.at.position - one.thing.at.position,
            Vec3::new(1.0, -0.5, 0.0),
        );

        let place = Place {
            at: Vec3::ZERO,
            per_tick: Vec3::Z * -0.05,
        };
        runtime.tick().unwrap();
        let one = find(show.see_shown(&runtime, &BTreeMap::from([(pushed, place)])));
        near(one.thing.at.rotation.rotate(Vec3::Z), -Vec3::Z);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A clip from another file plays as one of the model's own, and a wrong one is named with its
    /// file and its clip.
    #[test]
    fn a_figure_plays_a_clip_from_another_file() {
        let go = "[[state]]\nname = \"go\"\nclips = [\"wave\"]\nwhen = \"moving\"\n";
        let extra = "[[figure.extra]]\nclip = \"wave\"\nmodel = \"models/other.glb\"\n";
        let marks = |text: &str| {
            let text = text.to_owned();
            move |folder: &Path| std::fs::write(folder.join("models/marks.json"), &text).unwrap()
        };
        let load = |name: &str, figure: &str, change: &dyn Fn(&Path)| {
            let folder = acted(name, figure, go);
            change(&folder);
            let project = kepler_project::load(&folder).unwrap_or_else(|p| panic!("{p:#?}"));
            let models = Models::load_in(&Disk, &project, &folder);
            let _ = std::fs::remove_dir_all(&folder);
            let root = format!("{}/", folder.display());
            models.map_err(|e| e.replace(&root, ""))
        };
        let models = load("extra", extra, &|_| {}).unwrap();
        let character = &models.characters[0];
        let clip = character
            .clips
            .get(character.clips.states().get("go").unwrap());
        assert_eq!(character.model.clips[clip.unwrap()].name, "wave");

        let refused = |name: &str, figure: &str, change: &dyn Fn(&Path)| {
            load(name, figure, change).unwrap_err()
        };
        let head = "models/thing.glb: the extra clip";
        assert_eq!(
            refused("extra-unplayed", &extra.replace("wave", "wav"), &|_| {}),
            format!("{head} wav: no state plays it: see clips in the figure map and in the states")
        );
        assert_eq!(
            refused("extra-twice", &extra.replace("wave", "Walk"), &|_| {}),
            format!("{head} Walk: the model has the clip walk already")
        );
        assert_eq!(
            refused("extra-hips", &format!("{extra}in_place = true\n"), &|_| {}),
            format!("{head} wave: in_place needs a bone named Hips")
        );
        let broken = |folder: &Path| std::fs::write(folder.join("models/other.glb"), "no").unwrap();
        let said = refused("extra-broken", extra, &broken);
        assert!(
            said.starts_with(&format!("{head} wave: models/other.glb: ")),
            "{said}"
        );
        let line = "markers = \"models/marks.json\"\n";
        let said = refused("extra-marks", &format!("{extra}{line}"), &marks("{"));
        assert!(
            said.starts_with(&format!("{head} wave: models/marks.json: ")),
            "{said}"
        );
        let said = refused("own-marks", &format!("{line}{extra}"), &marks("{"));
        assert!(said.starts_with("models/marks.json: "), "{said}");
        let nothing = marks("{ \"markers\": [] }");
        assert!(load("good-marks", &format!("{line}{extra}{line}"), &nothing).is_ok());
    }

    /// A copy of [`figured`] where the floor has its own controller, which owns `Look.Marked`,
    /// and a placement `marker` without a body. `extra` follows the figure of `Thing`.
    fn figured_with(name: &str, extra: &str) -> PathBuf {
        let folder = figured(name);
        let entities = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&entities).unwrap();
        let text = text
            .replace(
                "  - controller: Thing\n    instanceId: floor\n",
                "  - controller: Floor\n    instanceId: floor\n",
            )
            .replace(
                "regions:\n",
                "  - controller: Floor\n    instanceId: marker\n    position: [6, 1, 0]\nregions:\n",
            );
        let floor = "kind: TagRegistry\ntags:\n  - tag: Look.Marked\n    allowMultiple: false\n\
                     ---\nkind: Controller\nname: Floor\nattributeSets:\n  - name: ThingSet\n\
                     ownedTags:\n  - Look.Marked\n---\n";
        std::fs::write(&entities, format!("{floor}{text}")).unwrap();
        let figures = folder.join("figures.toml");
        let text = std::fs::read_to_string(&figures).unwrap();
        std::fs::write(&figures, format!("{text}\n{extra}")).unwrap();
        folder
    }

    /// A cue of a placement that nothing draws, and that the camera doesn't follow, plays from
    /// where it is placed, not from the listener.
    #[test]
    fn a_placement_that_nothing_draws_is_heard_where_it_is() {
        let folder = figured_with("unfigured", "");
        let mut player = crate::player::Player::new(show_of(&folder));
        player.step().unwrap();
        let marker = (player.game().runtime().entity("marker")).unwrap();
        let picture = player.picture();
        assert!(
            picture
                .things
                .iter()
                .all(|t| { t.at.position != Vec3::new(6.0, 1.0, 0.0) })
        );
        assert_eq!(
            picture.emitters.get(&marker.to_bits()),
            Some(&[6.0, 1.0, 0.0])
        );
        // A body plays from where it is drawn.
        let thing = (player.game().runtime().entity("thing-2")).unwrap();
        assert!(picture.emitters.contains_key(&thing.to_bits()));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A figure that names a tag draws a body that holds it, though nothing else picks it.
    #[test]
    fn a_figure_draws_a_body_by_its_tag() {
        let extra = "[[figure]]\ntag = \"Look.Marked\"\nmodel = \"models/thing.gltf\"\nscale = 3\n";
        let folder = figured_with("tagged", extra);
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let floor = runtime.runtime().entity("floor").unwrap();
        let floor = seen.iter().find(|s| s.key.0 == floor).unwrap();
        let figure = floor
            .figure
            .as_ref()
            .expect("the figure of its tag draws it");
        assert_eq!(figure.scale, 3.0);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A placement without a body is drawn where it was placed, once, when a figure draws it.
    #[test]
    fn a_figure_draws_a_placement_without_a_body() {
        let extra = "[[figure]]\ninstance = \"marker\"\nmodel = \"models/thing.gltf\"\nscale = 4\n";
        let folder = figured_with("marked", extra);
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let marker = runtime.runtime().entity("marker").unwrap();
        let drawn: Vec<_> = seen.iter().filter(|s| s.key.0 == marker).collect();
        assert_eq!(drawn.len(), 1);
        let figure = drawn[0].figure.as_ref().expect("its figure draws it");
        assert_eq!(figure.scale, 4.0);
        assert_eq!(drawn[0].thing.at.position, Vec3::new(6.0, 1.0, 0.0));
        // Each body is drawn once too.
        assert_eq!(seen.len(), show.project.bodies.len() + 1);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A placement without a name or a body is drawn where it was placed, when a figure picks
    /// its controller.
    #[test]
    fn a_figure_draws_a_placement_without_a_name_by_its_controller() {
        let extra =
            "[[figure]]\ncontroller = \"Floor\"\nmodel = \"models/thing.gltf\"\nscale = 5\n";
        let folder = figured_with("anonymous", extra);
        let entities = folder.join("entities/field.yaml");
        let text = std::fs::read_to_string(&entities).unwrap().replace(
            "regions:\n",
            "  - controller: Floor\n    position: [-7, 2, 0]\nregions:\n",
        );
        std::fs::write(&entities, text).unwrap();
        let mut show = show_of(&folder);
        let mut runtime = show.start();
        runtime.tick().unwrap();
        let seen = show.see(&runtime);
        let at = Vec3::new(-7.0, 2.0, 0.0);
        let drawn: Vec<_> = seen.iter().filter(|s| s.thing.at.position == at).collect();
        assert_eq!(drawn.len(), 1);
        let figure = drawn[0]
            .figure
            .as_ref()
            .expect("its controller's figure draws it");
        assert_eq!(figure.scale, 5.0);
        // The bodies, the marker and the placement without a name, each once.
        assert_eq!(seen.len(), show.project.bodies.len() + 2);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The figure map's clips take the place of those of the states file for its model.
    #[test]
    fn the_clips_of_a_figure_replace_those_of_its_state() {
        let text = "rest = \"a\"\n[[state]]\nname = \"a\"\nclips = [\"x\"]\n";
        let clips = BTreeMap::from([("a".to_owned(), vec!["y".to_owned(), "z".to_owned()])]);
        let changed: toml::Table =
            toml::from_str(&crate::presented::with_clips(text, &clips).unwrap()).unwrap();
        assert_eq!(
            changed["state"][0]["clips"],
            toml::Value::Array(vec!["y".into(), "z".into()])
        );
        assert_eq!(
            crate::presented::with_clips(text, &BTreeMap::new()).unwrap(),
            text
        );
    }
}
