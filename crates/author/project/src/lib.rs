//! Reads a project: the folder of a game, which the engine loads with no Rust of its own
//! (decision 0012).
//!
//! A `project.toml` at its root names, in general terms only, the UGAS documents and scenes, the
//! blocks and the order of their systems in each tick, the input documents, the presentation and
//! the roles, the figure map and the camera rigs. [`load`] reads it, loads the documents with `kepler-content`, and checks that every
//! name resolves. `docs/guide/concepts/projects.md` describes the format.

mod file;
mod look;
mod paths;
mod tables;

pub use look::{
    Axis, Camera, Control, Drawn, Extra, Faces, Figure, Frame, Mark, OWN, Shows, Turns, figure_of,
};

use file::{BodyEntry, File, MotionName, ShapeName, StartEntry, Taker};
use kepler_content::{Disk, Files, Game, Kind};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Path, PathBuf};

/// The name of the file at the root of a project.
pub const PROJECT_FILE: &str = "project.toml";

/// The most bytes of `project.toml`, and of each other TOML file that the loader reads.
pub const MAX_PROJECT_FILE: u64 = 1 << 20;

/// The most bodies of a project: as many as the physics of one world takes.
pub const MAX_BODIES: usize = 16384;

/// A project whose names all resolve.
#[derive(Clone, Debug)]
pub struct Project {
    pub name: String,
    /// The documents of all its document and input folders, loaded together.
    pub game: Game,
    /// What an author should know about the documents but doesn't have to change.
    pub notes: Vec<Problem>,
    pub blocks: Vec<Block>,
    /// The systems that run in each tick, in this order. Each system of each block is here once.
    pub tick: Vec<SystemRef>,
    /// The whole tick: the engine's steps, each once, and the systems of [`tick`](Self::tick) in
    /// their order. The steps that `tick` doesn't name come first, in the order of [`Step`].
    pub order: Vec<Step>,
    /// The rigid bodies of placements, in the order of the file.
    pub bodies: Vec<Body>,
    /// The components that placements start with, in the order of the file. Each placement is here
    /// at most once.
    pub starts: Vec<Start>,
    pub presentation: Presentation,
    /// In the order of the file: a newcomer gets the first role that still has a seat.
    pub roles: Vec<Role>,
    /// What draws the entities, from `presentation.figures`.
    pub figures: Vec<Figure>,
    /// What is shown with the entities besides, from the same files.
    pub marks: Vec<Mark>,
    /// From `presentation.cameras`, in the order of the file.
    pub cameras: Vec<Camera>,
    /// The sound table of `presentation.sounds` joined with those of the blocks, as one
    /// `sounds.toml` whose files are relative to the project. `None` if there is no table.
    pub sound_table: Option<String>,
    /// The same for the animation states of `presentation.states`.
    pub state_table: Option<String>,
}

/// A block of a project.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub name: String,
    /// Its folder, relative to the project. It holds a `block.toml`.
    pub path: PathBuf,
    /// Its compiled systems, relative to the project.
    pub code: Option<PathBuf>,
    /// The systems that its code holds.
    pub systems: Vec<String>,
}

/// A system of a block, which runs once in each tick.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemRef {
    pub block: String,
    pub system: String,
}

/// One step of a tick.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// UGAS: effects, abilities and the clock. `ugas` in the tick.
    Ugas,
    /// The rigid bodies move. `physics` in the tick.
    Physics,
    /// Who entered a region gets its effects, who left loses them. `regions` in the tick.
    Regions,
    /// The system of [`Project::tick`] at this index.
    System(usize),
}

impl Step {
    /// The engine's steps, by their names in the tick, in the order they run unless the tick says
    /// otherwise.
    pub const ENGINE: [(&str, Step); 3] = [
        ("ugas", Step::Ugas),
        ("physics", Step::Physics),
        ("regions", Step::Regions),
    ];
}

/// A rigid body of a placement. The engine checks the sizes and speeds it can simulate when the
/// game starts.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// The instance name of a placement with a position, in exactly one scene.
    pub placement: String,
    pub shape: Shape,
    pub motion: Motion,
    /// Metres per second when the game starts. Zero for a static body.
    pub velocity: [f64; 3],
}

/// Centred on the body. Lengths in metres, each finite and above zero.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Sphere {
        radius: f64,
    },
    Box {
        half: [f64; 3],
    },
    /// Along Y. `length` is that of the straight part.
    Capsule {
        length: f64,
        radius: f64,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// Never moves: a floor or a wall.
    Static,
    /// Falls, and is pushed.
    Dynamic,
}

/// The components of the project's blocks that one placement has when the game starts. Whether a
/// block declares them is for the engine to say, which has the blocks' code.
#[derive(Clone, Debug, PartialEq)]
pub struct Start {
    /// The name of a scene.
    pub scene: String,
    /// The instance name of a placement of that scene.
    pub placement: String,
    /// The numbers of each component, each finite.
    pub components: BTreeMap<String, Vec<f64>>,
}

/// What shows the game and plays its sounds. Every path is relative to the project and exists.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Presentation {
    pub screens: Vec<PathBuf>,
    pub render: Option<PathBuf>,
    pub presets: Option<PathBuf>,
    pub sounds: Option<PathBuf>,
    /// The animation states.
    pub states: Option<PathBuf>,
    /// Files or folders.
    pub models: Vec<PathBuf>,
    /// Files or folders.
    pub textures: Vec<PathBuf>,
    /// The figure map: which model draws which entities.
    pub figures: Option<PathBuf>,
    /// The camera rigs.
    pub cameras: Option<PathBuf>,
}

/// Who may send which actions, and which entities they control. A newcomer with no role watches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    /// How many may hold it at once, in the order they join. `None` for any number.
    pub seats: Option<u32>,
    pub people: bool,
    pub agents: bool,
    /// Names of `InputActionSet` documents: their actions may be sent.
    pub sets: Vec<String>,
    /// Names of `InputAction` documents that may be sent, besides those of `sets`.
    pub actions: Vec<String>,
    /// Instance names of placements, or names of controllers for every entity that has one.
    pub controls: Vec<String>,
    /// The name of the camera that a seat of the role looks through. `None` for the project's
    /// first.
    pub camera: Option<String>,
}

/// Something wrong with a project, in one file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    /// Relative to the project, with `/` in between.
    pub file: String,
    /// Where in the file, such as `roles[0].sets[1]` or a JSON pointer in a document. Empty for the
    /// whole file.
    pub field: String,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.file)?;
        if !self.field.is_empty() {
            write!(f, ": {}", self.field)?;
        }
        write!(f, ": {}", self.message)
    }
}

/// Collects the problems of `project.toml`.
#[derive(Default)]
struct Problems(Vec<Problem>);

impl Problems {
    fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(Problem {
            file: PROJECT_FILE.into(),
            field: field.into(),
            message: message.into(),
        });
    }
}

/// Reads and checks the project in `folder`.
///
/// # Errors
/// Everything that is wrong, each with its file and its field. A file that can't be read is one
/// of them.
pub fn load(folder: &Path) -> Result<Project, Vec<Problem>> {
    load_in(&Disk, folder)
}

/// [`load`], with the files of `files`, such as a project in memory.
///
/// # Errors
/// As [`load`].
pub fn load_in(files: &dyn Files, folder: &Path) -> Result<Project, Vec<Problem>> {
    let mut problems = Problems::default();
    let file = match File::read(files, folder) {
        Ok(file) => file,
        Err(problem) => return Err(vec![problem]),
    };
    if file.name.trim().is_empty() {
        problems.add("name", "is empty");
    }

    let mut reports = Vec::new();
    let mut input_sources = BTreeSet::new();
    // Without all its documents, every role would seem to name something that isn't there.
    let mut all_read = true;
    for (list, field) in [(&file.documents, "documents"), (&file.input, "input")] {
        for (i, path) in list.iter().enumerate() {
            let field = format!("{field}[{i}]");
            let Some(path) = paths::folder(files, folder, path, &field, &mut problems) else {
                all_read = false;
                continue;
            };
            match kepler_content::check_folder_in(files, &folder.join(&path)) {
                Ok(found) => {
                    for mut report in found {
                        let prefix = paths::shown(&path);
                        let source = |s: &mut String| *s = format!("{prefix}/{s}");
                        report
                            .documents
                            .iter_mut()
                            .for_each(|d| source(&mut d.source));
                        report
                            .problems
                            .iter_mut()
                            .for_each(|p| source(&mut p.source));
                        report.notes.iter_mut().for_each(|p| source(&mut p.source));
                        if field.starts_with("input") {
                            input_sources.extend(
                                report
                                    .documents
                                    .iter()
                                    .map(|d| (d.source.clone(), d.index, d.kind)),
                            );
                        }
                        reports.push(report);
                    }
                }
                Err(error) => {
                    all_read = false;
                    problems.add(field, format!("can't be read: {error}"));
                }
            }
        }
    }
    for (source, index, kind) in &input_sources {
        if !matches!(
            kind,
            Kind::InputAction | Kind::InputActionSet | Kind::InputMapping | Kind::InputModifier
        ) {
            problems.0.push(Problem {
                file: source.clone(),
                field: document_field(*index, ""),
                message: format!(
                    "{} isn't an input document: an input folder only takes InputAction, \
                     InputActionSet, InputMapping and InputModifier",
                    kind.name()
                ),
            });
        }
    }

    let blocks = blocks(files, folder, &file, &mut problems);
    let (tick, order) = tick(&file, &blocks, &mut problems);
    let presentation = presentation(files, folder, &file.presentation, &mut problems);
    // A block's tables join the project's own, see `tables`.
    let folders = blocks.iter().map(|b| b.path.clone());
    let folders: Vec<_> = folders
        .filter(|path| !path.as_os_str().is_empty())
        .collect();
    let mut joined = |own: &Option<PathBuf>, name, list, named, file| {
        let mut sources: Vec<_> = own.iter().cloned().collect();
        for block in &folders {
            sources.extend(tables::of_block(
                files,
                folder,
                block,
                name,
                &mut problems.0,
            ));
        }
        let text = tables::join(files, folder, &sources, list, named, file, &mut problems.0);
        (text, sources)
    };
    let (sound_table, _) = joined(
        &presentation.sounds,
        "sounds.toml",
        "sound",
        tables::sound_name,
        Some("file"),
    );
    let (state_table, state_files) = joined(
        &presentation.states,
        "states.toml",
        "state",
        tables::state_name,
        None,
    );
    let look = look::read(
        files,
        folder,
        presentation.figures.as_deref(),
        presentation.cameras.as_deref(),
        state_table.as_deref(),
        &state_files,
        &presentation.models,
        &folders,
        &mut problems.0,
    );

    let loaded = kepler_content::load(reports);
    let content = |p: kepler_content::Problem| Problem {
        field: document_field(p.document, &p.path),
        file: p.source,
        message: p.message,
    };
    problems.0.extend(loaded.problems.into_iter().map(content));
    if loaded.more {
        problems.add("", "the documents have more problems than these");
    }
    let notes = loaded.notes.into_iter().map(content).collect();
    let (Some(game), true) = (loaded.game, all_read) else {
        return Err(problems.0);
    };
    let roles = roles(&file, &game, &mut problems);
    let bodies = bodies(&file.bodies, &game, &mut problems);
    let starts = starts(file.starts, &game, &mut problems);
    let (figures, marks, cameras) = seen(look, &game, &mut problems);
    role_cameras(&roles, &cameras, &mut problems);
    if !problems.0.is_empty() {
        return Err(problems.0);
    }
    Ok(Project {
        name: file.name,
        game,
        notes,
        blocks,
        tick,
        order,
        bodies,
        starts,
        presentation,
        roles,
        figures,
        marks,
        cameras,
        sound_table,
        state_table,
    })
}

/// Where a problem of a document is: which one of its text, and the path in it.
fn document_field(index: usize, path: &str) -> String {
    match (index, path.is_empty()) {
        (0, _) => path.into(),
        (_, true) => format!("document {}", index + 1),
        (_, false) => format!("document {} {path}", index + 1),
    }
}

fn blocks(files: &dyn Files, folder: &Path, file: &File, problems: &mut Problems) -> Vec<Block> {
    let mut names = BTreeSet::new();
    let mut blocks = Vec::new();
    for (i, entry) in file.blocks.iter().enumerate() {
        let field = format!("blocks[{i}]");
        if !valid_name(&entry.name) {
            problems.add(format!("{field}.name"), name_rule(&entry.name));
        } else if !names.insert(entry.name.as_str()) {
            problems.add(
                format!("{field}.name"),
                format!("another block is named {}", entry.name),
            );
        }
        let path = paths::folder(
            files,
            folder,
            &entry.path,
            &format!("{field}.path"),
            problems,
        );
        if let Some(path) = &path {
            let manifest = path.join("block.toml");
            let field = format!("{field}.path");
            if let Some(manifest) =
                paths::file(files, folder, &paths::shown(&manifest), &field, problems)
            {
                let named = valid_name(&entry.name).then_some(entry.name.as_str());
                check_manifest(files, folder, &manifest, named, problems);
            }
        }
        let code = entry
            .code
            .as_ref()
            .and_then(|code| paths::file(files, folder, code, &format!("{field}.code"), problems));
        let mut systems = BTreeSet::new();
        for (j, system) in entry.systems.iter().enumerate() {
            let field = format!("{field}.systems[{j}]");
            if !valid_name(system) {
                problems.add(field, name_rule(system));
            } else if !systems.insert(system.as_str()) {
                problems.add(field, format!("{system} is there twice"));
            }
        }
        if !entry.systems.is_empty() && entry.code.is_none() {
            problems.add(format!("{field}.code"), "is needed for its systems");
        }
        blocks.push(Block {
            name: entry.name.clone(),
            path: path.unwrap_or_default(),
            code,
            systems: entry.systems.clone(),
        });
    }
    blocks
}

/// Reads a `block.toml` as `kepler-blocks` does, and checks that it declares the block's `name`.
fn check_manifest(
    files: &dyn Files,
    folder: &Path,
    manifest: &Path,
    name: Option<&str>,
    problems: &mut Problems,
) {
    let file = paths::shown(manifest);
    let mut report = |field: &str, message: String| {
        problems.0.push(Problem {
            file: file.clone(),
            field: field.into(),
            message,
        });
    };
    let limit = u64::try_from(kepler_blocks::MAX_MANIFEST).unwrap_or(u64::MAX);
    let read = files
        .read(&folder.join(manifest), limit + 1)
        .and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
        });
    let text = match read {
        Ok(text) => text,
        Err(e) => {
            report("", format!("can't be read: {e}"));
            return;
        }
    };
    match kepler_blocks::Manifest::parse(&text) {
        Ok(read) => {
            if let Some(name) = name.filter(|name| *name != read.name) {
                report(
                    "name",
                    format!("is {}, but project.toml names the block {name}", read.name),
                );
            }
        }
        Err(refused) => {
            for line in refused.0 {
                let line = line.strip_prefix("block.toml: ").unwrap_or(&line);
                // `kepler-blocks` starts with the key, as in "`name` starts with a small letter".
                let keyed = line
                    .strip_prefix('`')
                    .and_then(|rest| rest.split_once('`'))
                    .filter(|(key, _)| !key.is_empty());
                match keyed {
                    Some((key, rest)) => report(key, rest.trim_start().into()),
                    None => report("", line.into()),
                }
            }
        }
    }
}

fn tick(file: &File, blocks: &[Block], problems: &mut Problems) -> (Vec<SystemRef>, Vec<Step>) {
    let mut seen = BTreeSet::new();
    let mut tick = Vec::new();
    let mut order = Vec::new();
    for (i, entry) in file.tick.iter().enumerate() {
        let field = format!("tick[{i}]");
        let Some((block, system)) = entry.split_once('/') else {
            match Step::ENGINE.iter().find(|(name, _)| name == entry) {
                Some(_) if !seen.insert(entry.as_str()) => problems.add(
                    field,
                    format!("{entry} runs once in a tick, but is there twice"),
                ),
                Some((_, step)) => order.push(*step),
                None => problems.add(
                    field,
                    format!("{entry} isn't <block>/<system>, ugas, physics or regions"),
                ),
            }
            continue;
        };
        let Some(found) = blocks.iter().find(|b| b.name == block) else {
            problems.add(field, format!("no block is named {block}"));
            continue;
        };
        if !found.systems.iter().any(|s| s == system) {
            problems.add(field, format!("block {block} has no system {system}"));
        } else if !seen.insert(entry.as_str()) {
            problems.add(
                field,
                format!("{entry} runs once in a tick, but is there twice"),
            );
        } else {
            order.push(Step::System(tick.len()));
            tick.push(SystemRef {
                block: block.into(),
                system: system.into(),
            });
        }
    }
    for block in blocks {
        for system in &block.systems {
            let name = format!("{}/{system}", block.name);
            if !seen.contains(name.as_str()) {
                problems.add(
                    "tick",
                    format!("{name} is missing: each system must have its place"),
                );
            }
        }
    }
    let unnamed = Step::ENGINE
        .iter()
        .filter(|(name, _)| !seen.contains(name))
        .map(|(_, step)| *step);
    let order = unnamed.chain(order).collect();
    (tick, order)
}

/// Checks each body against the placements of the scenes. Whether the engine can simulate its
/// sizes is for the engine to say.
fn bodies(entries: &[BodyEntry], game: &Game, problems: &mut Problems) -> Vec<Body> {
    if entries.len() > MAX_BODIES {
        problems.add("bodies", format!("has more than {MAX_BODIES} bodies"));
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let mut bodies = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        let field = format!("bodies[{i}]");
        let count = problems.0.len();
        let placements: Vec<_> = game
            .scenes
            .iter()
            .flat_map(|s| &s.placements)
            .filter(|p| p.instance.as_deref() == Some(entry.placement.as_str()))
            .collect();
        let placement = format!("{field}.placement");
        match placements[..] {
            [] => problems.add(
                placement,
                format!("no placement instance is named {}", entry.placement),
            ),
            [one] if one.position.is_none() => {
                problems.add(placement, format!("{} has no position", entry.placement))
            }
            [_] => {
                if !seen.insert(entry.placement.as_str()) {
                    problems.add(placement, format!("{} has a body already", entry.placement));
                }
            }
            _ => problems.add(
                placement,
                format!("{} is in more than one scene", entry.placement),
            ),
        }
        let mut size = |name: &str, value: Option<f64>| {
            let value = value.unwrap_or_else(|| {
                problems.add(format!("{field}.{name}"), "is missing for this shape");
                1.0
            });
            if !(value.is_finite() && value > 0.0) {
                problems.add(
                    format!("{field}.{name}"),
                    "must be a finite number above zero",
                );
            }
            value
        };
        let shape = match entry.shape {
            ShapeName::Sphere => Shape::Sphere {
                radius: size("radius", entry.radius),
            },
            ShapeName::Box => {
                let half = entry.half.unwrap_or([1.0; 3]);
                for value in half {
                    size("half", Some(value));
                }
                if entry.half.is_none() {
                    size("half", None);
                }
                Shape::Box { half }
            }
            ShapeName::Capsule => Shape::Capsule {
                length: size("length", entry.length),
                radius: size("radius", entry.radius),
            },
        };
        let unused = [
            (
                "radius",
                entry.radius.is_some() && entry.shape == ShapeName::Box,
            ),
            (
                "half",
                entry.half.is_some() && entry.shape != ShapeName::Box,
            ),
            (
                "length",
                entry.length.is_some() && entry.shape != ShapeName::Capsule,
            ),
        ];
        for (name, _) in unused.iter().filter(|(_, unused)| *unused) {
            problems.add(format!("{field}.{name}"), "isn't a size of this shape");
        }
        let velocity = entry.velocity.unwrap_or_default();
        if !velocity.iter().all(|v| v.is_finite()) {
            problems.add(format!("{field}.velocity"), "must be finite");
        }
        let motion = match entry.motion {
            MotionName::Static => Motion::Static,
            MotionName::Dynamic => Motion::Dynamic,
        };
        if motion == Motion::Static && entry.velocity.is_some() {
            problems.add(format!("{field}.velocity"), "a static body never moves");
        }
        if problems.0.len() == count {
            bodies.push(Body {
                placement: entry.placement.clone(),
                shape,
                motion,
                velocity,
            });
        }
    }
    bodies
}

/// Checks the placements and the numbers of `starts`.
fn starts(entries: Vec<StartEntry>, game: &Game, problems: &mut Problems) -> Vec<Start> {
    let mut seen = BTreeSet::new();
    let mut starts = Vec::new();
    for (i, entry) in entries.into_iter().enumerate() {
        let field = format!("starts[{i}]");
        let StartEntry {
            scene,
            placement,
            components,
        } = entry;
        match game.scenes.iter().find(|s| s.name == scene) {
            None => problems.add(
                format!("{field}.scene"),
                format!("no scene is named {scene}"),
            ),
            Some(found) => {
                let mut instances = found
                    .placements
                    .iter()
                    .filter_map(|p| p.instance.as_deref());
                if !instances.any(|instance| instance == placement) {
                    problems.add(
                        format!("{field}.placement"),
                        format!("no placement instance of {scene} is named {placement}"),
                    );
                } else if !seen.insert((scene.clone(), placement.clone())) {
                    problems.add(
                        format!("{field}.placement"),
                        format!("{placement} of {scene} has its components already"),
                    );
                }
            }
        }
        for (name, numbers) in &components {
            for (j, _) in numbers.iter().enumerate().filter(|(_, n)| !n.is_finite()) {
                problems.add(
                    format!("{field}.components.{name}[{j}]"),
                    format!("must be a finite number, for {placement} of {scene}"),
                );
            }
        }
        starts.push(Start {
            scene,
            placement,
            components,
        });
    }
    starts
}

fn presentation(
    files: &dyn Files,
    folder: &Path,
    file: &file::Presentation,
    problems: &mut Problems,
) -> Presentation {
    let one = |path: &Option<String>, field: &str, problems: &mut Problems| {
        let path = path.as_ref()?;
        paths::file(
            files,
            folder,
            path,
            &format!("presentation.{field}"),
            problems,
        )
    };
    let many = |list: &[String], field: &str, any: bool, problems: &mut Problems| {
        let mut found = Vec::new();
        for (i, path) in list.iter().enumerate() {
            let field = format!("presentation.{field}[{i}]");
            let path = if any {
                paths::any(files, folder, path, &field, problems)
            } else {
                paths::file(files, folder, path, &field, problems)
            };
            found.extend(path);
        }
        found
    };
    Presentation {
        screens: many(&file.screens, "screens", false, problems),
        render: one(&file.render, "render", problems),
        presets: one(&file.presets, "presets", problems),
        sounds: one(&file.sounds, "sounds", problems),
        states: one(&file.states, "states", problems),
        models: many(&file.models, "models", true, problems),
        textures: many(&file.textures, "textures", true, problems),
        figures: one(&file.figures, "figures", problems),
        cameras: one(&file.cameras, "cameras", problems),
    }
}

/// The names of the documents of `kind`.
fn named(game: &Game, kind: Kind) -> BTreeSet<&str> {
    game.documents
        .iter()
        .filter(|d| d.kind == kind)
        .filter_map(|d| d.name())
        .collect()
}

/// The instance names of the placements of all scenes.
fn instances(game: &Game) -> BTreeSet<&str> {
    game.scenes
        .iter()
        .flat_map(|scene| &scene.placements)
        .filter_map(|p| p.instance.as_deref())
        .collect()
}

/// Checks the figure map and the camera rigs against the documents.
fn seen(
    look: look::Read<'_>,
    game: &Game,
    problems: &mut Problems,
) -> (Vec<Figure>, Vec<Mark>, Vec<Camera>) {
    let instances = instances(game);
    let controllers = named(game, Kind::GameplayController);
    let entities = instances.union(&controllers).copied().collect();
    let tags = game
        .documents
        .iter()
        .filter(|d| d.kind == Kind::GameplayTag)
        .filter_map(|d| d.value.as_map()?.get("tags")?.as_list())
        .flatten()
        .filter_map(|t| t.as_map()?.get("tag")?.as_text())
        .collect();
    let attributes = (game.documents.iter())
        .filter(|d| d.kind == Kind::AttributeSet)
        .filter_map(|d| d.value.as_map()?.get("attributes")?.as_list())
        .flatten()
        .filter_map(|a| a.as_map()?.get("name")?.as_text())
        .collect();
    let scenes = game.scenes.iter();
    let regions = scenes.flat_map(|s| &s.regions).map(|r| r.name.as_str());
    let names = look::Names {
        entities: &entities,
        instances: &instances,
        controllers: &controllers,
        tags: &tags,
        attributes: &attributes,
        abilities: &named(game, Kind::GameplayAbility),
        regions: &regions.collect(),
        actions: &named(game, Kind::InputAction),
    };
    look::check(look, &names, &mut problems.0)
}

fn roles(file: &File, game: &Game, problems: &mut Problems) -> Vec<Role> {
    let sets = named(game, Kind::InputActionSet);
    let actions = named(game, Kind::InputAction);
    let mut entities = named(game, Kind::GameplayController);
    entities.extend(instances(game));

    let mut names = BTreeSet::new();
    let mut roles = Vec::new();
    for (i, entry) in file.roles.iter().enumerate() {
        let field = format!("roles[{i}]");
        if !valid_name(&entry.name) {
            problems.add(format!("{field}.name"), name_rule(&entry.name));
        } else if !names.insert(entry.name.as_str()) {
            problems.add(
                format!("{field}.name"),
                format!("another role is named {}", entry.name),
            );
        }
        if entry.seats == Some(0) {
            problems.add(
                format!("{field}.seats"),
                "is 0, so nobody could hold the role",
            );
        }
        if entry.takers.as_ref().is_some_and(Vec::is_empty) {
            problems.add(
                format!("{field}.takers"),
                "is empty, so nobody could hold the role",
            );
        }
        let checks = [
            ("sets", &entry.sets, &sets, "no InputActionSet is named"),
            (
                "actions",
                &entry.actions,
                &actions,
                "no InputAction is named",
            ),
            (
                "controls",
                &entry.controls,
                &entities,
                "no placement instance or controller is named",
            ),
        ];
        for (list, values, known, missing) in checks {
            for (j, value) in values.iter().enumerate() {
                if !known.contains(value.as_str()) {
                    problems.add(format!("{field}.{list}[{j}]"), format!("{missing} {value}"));
                }
            }
        }
        let takers = entry
            .takers
            .as_deref()
            .unwrap_or(&[Taker::Person, Taker::Agent]);
        roles.push(Role {
            name: entry.name.clone(),
            seats: entry.seats,
            people: takers.contains(&Taker::Person),
            agents: takers.contains(&Taker::Agent),
            sets: entry.sets.clone(),
            actions: entry.actions.clone(),
            controls: entry.controls.clone(),
            camera: entry.camera.clone(),
        });
    }
    roles
}

/// Checks that the camera each role names is one of the project's.
fn role_cameras(roles: &[Role], cameras: &[Camera], problems: &mut Problems) {
    for (i, role) in roles.iter().enumerate() {
        if let Some(camera) = &role.camera
            && !cameras.iter().any(|c| c.name == *camera)
        {
            problems.add(
                format!("roles[{i}].camera"),
                format!(
                    "no camera is named {camera}: name one of presentation.cameras or of a \
                     block's cameras.toml, or leave it out for the first"
                ),
            );
        }
    }
}

/// A name of a block, a system or a role: letters, digits, `-` and `_`, as in a path or a command.
fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn name_rule(name: &str) -> String {
    format!("{name:?} isn't a name: 1 to 64 ASCII letters, digits, - or _")
}
