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

pub use look::{Axis, Camera, Control, Drawn, Figure, figure_of};

use file::{File, Taker};
use kepler_content::{Game, Kind};
use std::collections::BTreeSet;
use std::fmt;
use std::io::Read;
use std::path::{Path, PathBuf};

/// The name of the file at the root of a project.
pub const PROJECT_FILE: &str = "project.toml";

/// The most bytes of `project.toml`, and of each other TOML file that the loader reads.
pub const MAX_PROJECT_FILE: u64 = 1 << 20;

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
    pub presentation: Presentation,
    /// In the order of the file: a newcomer gets the first role that still has a seat.
    pub roles: Vec<Role>,
    /// What draws the entities, from `presentation.figures`.
    pub figures: Vec<Figure>,
    /// From `presentation.cameras`, in the order of the file.
    pub cameras: Vec<Camera>,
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
    let mut problems = Problems::default();
    let file = match File::read(folder) {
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
            let Some(path) = paths::folder(folder, path, &field, &mut problems) else {
                all_read = false;
                continue;
            };
            match kepler_content::check_folder(&folder.join(&path)) {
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

    let blocks = blocks(folder, &file, &mut problems);
    let tick = tick(&file, &blocks, &mut problems);
    let presentation = presentation(folder, &file.presentation, &mut problems);
    let look = look::read(
        folder,
        presentation.figures.as_deref(),
        presentation.cameras.as_deref(),
        presentation.states.as_deref(),
        &presentation.models,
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
    let (figures, cameras) = seen(look, &game, &mut problems);
    if !problems.0.is_empty() {
        return Err(problems.0);
    }
    Ok(Project {
        name: file.name,
        game,
        notes,
        blocks,
        tick,
        presentation,
        roles,
        figures,
        cameras,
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

fn blocks(folder: &Path, file: &File, problems: &mut Problems) -> Vec<Block> {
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
        let path = paths::folder(folder, &entry.path, &format!("{field}.path"), problems);
        if let Some(path) = &path {
            let manifest = path.join("block.toml");
            let field = format!("{field}.path");
            if let Some(manifest) = paths::file(folder, &paths::shown(&manifest), &field, problems)
            {
                let named = valid_name(&entry.name).then_some(entry.name.as_str());
                check_manifest(folder, &manifest, named, problems);
            }
        }
        let code = entry
            .code
            .as_ref()
            .and_then(|code| paths::file(folder, code, &format!("{field}.code"), problems));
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
fn check_manifest(folder: &Path, manifest: &Path, name: Option<&str>, problems: &mut Problems) {
    let file = paths::shown(manifest);
    let mut report = |field: &str, message: String| {
        problems.0.push(Problem {
            file: file.clone(),
            field: field.into(),
            message,
        });
    };
    let mut text = String::new();
    let limit = u64::try_from(kepler_blocks::MAX_MANIFEST).unwrap_or(u64::MAX);
    if let Err(e) = std::fs::File::open(folder.join(manifest))
        .and_then(|f| f.take(limit + 1).read_to_string(&mut text))
    {
        report("", format!("can't be read: {e}"));
        return;
    }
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

fn tick(file: &File, blocks: &[Block], problems: &mut Problems) -> Vec<SystemRef> {
    let mut seen = BTreeSet::new();
    let mut tick = Vec::new();
    for (i, entry) in file.tick.iter().enumerate() {
        let field = format!("tick[{i}]");
        let Some((block, system)) = entry.split_once('/') else {
            problems.add(field, format!("{entry} isn't <block>/<system>"));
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
    tick
}

fn presentation(folder: &Path, file: &file::Presentation, problems: &mut Problems) -> Presentation {
    let one = |path: &Option<String>, field: &str, problems: &mut Problems| {
        let path = path.as_ref()?;
        paths::file(folder, path, &format!("presentation.{field}"), problems)
    };
    let many = |list: &[String], field: &str, any: bool, problems: &mut Problems| {
        let mut found = Vec::new();
        for (i, path) in list.iter().enumerate() {
            let field = format!("presentation.{field}[{i}]");
            let path = if any {
                paths::any(folder, path, &field, problems)
            } else {
                paths::file(folder, path, &field, problems)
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
fn seen(look: look::Read, game: &Game, problems: &mut Problems) -> (Vec<Figure>, Vec<Camera>) {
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
    let names = look::Names {
        entities: &entities,
        instances: &instances,
        controllers: &controllers,
        tags: &tags,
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
        });
    }
    roles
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
