//! How a project is seen: its figure map, which says what draws each entity, and its camera
//! rigs, which say how input moves each camera. Nothing here is a camera mode: a view from
//! behind or from above is a rig that a project writes.

use crate::file::read_toml;
use crate::{Problem, name_rule, paths, valid_name};
use kepler_content::Files;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// What draws the entities that match: a model, at a scale, with the clips of its states.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub draws: Drawn,
    /// A file among `presentation.models`, relative to the project.
    pub model: PathBuf,
    /// How much bigger the model is drawn than it is written. More than 0.
    pub scale: f32,
    /// For an animation state of `presentation.states`, the names of its clip in this model,
    /// the first one that the model has first. A state that isn't here uses the clips of
    /// `states.toml`.
    pub clips: BTreeMap<String, Vec<String>>,
}

/// Which entities a [`Figure`] draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Drawn {
    /// The placement of a scene with this instance name.
    Instance(String),
    /// Every entity with this controller.
    Controller(String),
    /// Every entity with this tag.
    Tag(String),
}

/// The figure that draws an entity, of `figures` in the order of the file. Several figures can
/// match one entity, such as one for its instance and one for its controller. The most precise
/// one wins: its instance, else its controller, else the first figure of the file that draws
/// one of its `tags`. `None` when nothing draws it.
pub fn figure_of<'a>(
    figures: &'a [Figure],
    instance: Option<&str>,
    controller: Option<&str>,
    tags: &[&str],
) -> Option<&'a Figure> {
    let by = |wanted: &dyn Fn(&Drawn) -> bool| figures.iter().find(|f| wanted(&f.draws));
    by(&|d| matches!(d, Drawn::Instance(n) if Some(n.as_str()) == instance))
        .or_else(|| by(&|d| matches!(d, Drawn::Controller(n) if Some(n.as_str()) == controller)))
        .or_else(|| by(&|d| matches!(d, Drawn::Tag(n) if tags.contains(&n.as_str()))))
}

/// A camera, and the input actions that move it.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub name: String,
    /// A placement instance or a controller that the camera goes along with. `None` for a
    /// camera that stays where it is put.
    pub follow: Option<String>,
    /// Where it is at the start: from the origin without `follow`, else from what it follows,
    /// turned as that is.
    pub position: [f32; 3],
    /// Yaw, pitch and roll at the start, in degrees.
    pub rotation: [f32; 3],
    /// How much of the turn of what it follows the offset and facing take.
    pub turns: Turns,
    /// At the start. 1 is the view as written, 2 shows things twice as big.
    pub zoom: f32,
    /// At most one for each [`Axis`].
    pub controls: Vec<Control>,
}

/// How much of the turn of what a camera follows the camera takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Turns {
    /// The whole rotation: a camera behind a body that rolls tumbles with it.
    #[default]
    All,
    /// Only the turn about the up axis: the camera stays level.
    Heading,
    /// None: the offset stays along the axes of the world.
    None,
}

/// One value of a camera, which an input action drives.
#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub axis: Axis,
    /// The name of an `InputAction`.
    pub action: String,
    /// How much the value changes in a second while the action is at 1.
    pub rate: f32,
    /// The value never goes below it.
    pub min: Option<f32>,
    /// The value never goes above it.
    pub max: Option<f32>,
    /// How many seconds the camera takes to close most of the gap to the value. 0 for at once.
    pub smoothing: f32,
}

/// What a [`Control`] changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum Axis {
    #[serde(rename = "x")]
    X,
    #[serde(rename = "y")]
    Y,
    #[serde(rename = "z")]
    Z,
    #[serde(rename = "yaw")]
    Yaw,
    #[serde(rename = "pitch")]
    Pitch,
    #[serde(rename = "roll")]
    Roll,
    #[serde(rename = "zoom")]
    Zoom,
}

impl Axis {
    /// Its value at the start of `camera`.
    fn start(self, camera: &CameraEntry) -> f32 {
        match self {
            Self::X => camera.position[0],
            Self::Y => camera.position[1],
            Self::Z => camera.position[2],
            Self::Yaw => camera.rotation[0],
            Self::Pitch => camera.rotation[1],
            Self::Roll => camera.rotation[2],
            Self::Zoom => camera.zoom,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
            Self::Z => "z",
            Self::Yaw => "yaw",
            Self::Pitch => "pitch",
            Self::Roll => "roll",
            Self::Zoom => "zoom",
        }
    }
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct FiguresFile {
    #[serde(default)]
    figure: Vec<FigureEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FigureEntry {
    instance: Option<String>,
    controller: Option<String>,
    tag: Option<String>,
    model: String,
    #[serde(default = "one")]
    scale: f32,
    #[serde(default)]
    clips: BTreeMap<String, Vec<String>>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct CamerasFile {
    #[serde(default)]
    camera: Vec<CameraEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CameraEntry {
    name: String,
    follow: Option<String>,
    #[serde(default)]
    position: [f32; 3],
    #[serde(default)]
    rotation: [f32; 3],
    #[serde(default)]
    turns: Turns,
    #[serde(default = "one")]
    zoom: f32,
    #[serde(default)]
    control: Vec<ControlEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlEntry {
    axis: Axis,
    action: String,
    rate: f32,
    min: Option<f32>,
    max: Option<f32>,
    #[serde(default)]
    smoothing: f32,
}

fn one() -> f32 {
    1.0
}

/// Only the names of the states: `kepler-anim` reads and checks the rest of the file.
#[derive(Deserialize)]
struct StatesFile {
    #[serde(default)]
    state: Vec<StateName>,
}

#[derive(Deserialize)]
struct StateName {
    name: String,
}

/// The files of the look, read but not yet checked against the documents.
pub(crate) struct Read<'a> {
    figures: Option<(String, FiguresFile)>,
    cameras: Option<(String, CamerasFile)>,
    /// The states of `presentation.states`, if it is there and names them.
    states: Option<BTreeSet<String>>,
    models: Vec<PathBuf>,
    files: &'a dyn Files,
    folder: PathBuf,
}

/// Reads the figure map and the camera rigs that `presentation` names. Each one is a path that
/// was found.
pub(crate) fn read<'a>(
    files: &'a dyn Files,
    folder: &Path,
    figures: Option<&Path>,
    cameras: Option<&Path>,
    states: Option<&Path>,
    models: &[PathBuf],
    problems: &mut Vec<Problem>,
) -> Read<'a> {
    let figures = take(files, folder, figures, problems);
    let cameras = take(files, folder, cameras, problems);
    // Only a figure map names states.
    let states = states.filter(|_| figures.is_some());
    let states = take(files, folder, states, problems)
        .map(|(_, file): (String, StatesFile)| file.state.into_iter().map(|s| s.name).collect());
    Read {
        figures,
        cameras,
        states,
        models: models.to_vec(),
        files,
        folder: folder.to_path_buf(),
    }
}

fn take<T: DeserializeOwned>(
    files: &dyn Files,
    folder: &Path,
    path: Option<&Path>,
    problems: &mut Vec<Problem>,
) -> Option<(String, T)> {
    let shown = paths::shown(path?);
    match read_toml(files, folder, &shown) {
        Ok(file) => Some((shown, file)),
        Err(problem) => {
            problems.push(problem);
            None
        }
    }
}

/// What the documents name, for the look to point at.
pub(crate) struct Names<'a> {
    pub entities: &'a BTreeSet<&'a str>,
    pub instances: &'a BTreeSet<&'a str>,
    pub controllers: &'a BTreeSet<&'a str>,
    pub tags: &'a BTreeSet<&'a str>,
    pub actions: &'a BTreeSet<&'a str>,
}

/// Checks the figure map and the camera rigs against the documents and the other files.
pub(crate) fn check(
    read: Read<'_>,
    names: &Names<'_>,
    problems: &mut Vec<Problem>,
) -> (Vec<Figure>, Vec<Camera>) {
    let figures = read
        .figures
        .as_ref()
        .map_or_else(Vec::new, |(file, figures)| {
            check_figures(file, figures, &read, names, problems)
        });
    let cameras = read
        .cameras
        .as_ref()
        .map_or_else(Vec::new, |(file, cameras)| {
            check_cameras(file, cameras, names, problems)
        });
    (figures, cameras)
}

fn check_figures(
    file: &str,
    figures: &FiguresFile,
    read: &Read<'_>,
    names: &Names<'_>,
    problems: &mut Vec<Problem>,
) -> Vec<Figure> {
    let mut add = |field: String, message: String| {
        problems.push(Problem {
            file: file.into(),
            field,
            message,
        });
    };
    let mut found = Vec::new();
    let mut drawn = BTreeSet::new();
    for (i, entry) in figures.figure.iter().enumerate() {
        let field = format!("figure[{i}]");
        let picks = [
            (
                "instance",
                &entry.instance,
                names.instances,
                "no placement instance is named",
            ),
            (
                "controller",
                &entry.controller,
                names.controllers,
                "no controller is named",
            ),
            ("tag", &entry.tag, names.tags, "no tag is named"),
        ];
        let given: Vec<_> = picks.iter().filter(|p| p.1.is_some()).collect();
        let draws = match given.as_slice() {
            [(key, Some(name), known, missing)] => {
                if !known.contains(name.as_str()) {
                    add(format!("{field}.{key}"), format!("{missing} {name}"));
                } else if !drawn.insert((*key, name.as_str())) {
                    add(
                        format!("{field}.{key}"),
                        format!("another figure draws the {key} {name}"),
                    );
                }
                let name = name.clone();
                match *key {
                    "instance" => Drawn::Instance(name),
                    "controller" => Drawn::Controller(name),
                    _ => Drawn::Tag(name),
                }
            }
            _ => {
                add(
                    field.clone(),
                    "names what it draws with exactly one of instance, controller or tag".into(),
                );
                continue;
            }
        };
        let model = Path::new(&entry.model);
        let mut local = crate::Problems::default();
        let there = paths::file(
            read.files,
            &read.folder,
            &entry.model,
            &format!("{field}.model"),
            &mut local,
        );
        for problem in local.0 {
            add(problem.field, problem.message);
        }
        if there.is_some() && !read.models.iter().any(|m| model.starts_with(m)) {
            add(
                format!("{field}.model"),
                format!("{} isn't one of presentation.models", entry.model),
            );
        }
        if !(entry.scale.is_finite() && entry.scale > 0.0) {
            add(
                format!("{field}.scale"),
                format!("is {}, but must be more than 0", entry.scale),
            );
        }
        for (state, clips) in &entry.clips {
            let at = format!("{field}.clips.{state}");
            match &read.states {
                None => add(
                    at,
                    "names a state, but presentation.states names none".into(),
                ),
                Some(states) if !states.contains(state) => {
                    add(at, format!("no animation state is named {state}"));
                }
                Some(_) if clips.is_empty() => add(at, "names no clip".into()),
                Some(_) => {}
            }
        }
        found.push(Figure {
            draws,
            model: model.to_path_buf(),
            scale: entry.scale,
            clips: entry.clips.clone(),
        });
    }
    found
}

fn check_cameras(
    file: &str,
    cameras: &CamerasFile,
    names: &Names<'_>,
    problems: &mut Vec<Problem>,
) -> Vec<Camera> {
    let mut add = |field: String, message: String| {
        problems.push(Problem {
            file: file.into(),
            field,
            message,
        });
    };
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    for (i, entry) in cameras.camera.iter().enumerate() {
        let field = format!("camera[{i}]");
        if !valid_name(&entry.name) {
            add(format!("{field}.name"), name_rule(&entry.name));
        } else if !seen.insert(entry.name.as_str()) {
            add(
                format!("{field}.name"),
                format!("another camera is named {}", entry.name),
            );
        }
        if let Some(follow) = &entry.follow
            && !names.entities.contains(follow.as_str())
        {
            add(
                format!("{field}.follow"),
                format!("no placement instance or controller is named {follow}"),
            );
        }
        if entry.follow.is_none() && entry.turns != Turns::All {
            add(
                format!("{field}.turns"),
                "only a camera that follows something turns with it".into(),
            );
        }
        let vectors = [("position", entry.position), ("rotation", entry.rotation)];
        for (key, vector) in vectors {
            if vector.iter().any(|v| !v.is_finite()) {
                add(format!("{field}.{key}"), "must hold finite numbers".into());
            }
        }
        if !(entry.zoom.is_finite() && entry.zoom > 0.0) {
            add(
                format!("{field}.zoom"),
                format!("is {}, but must be more than 0", entry.zoom),
            );
        }
        let mut axes = BTreeSet::new();
        for (j, control) in entry.control.iter().enumerate() {
            let field = format!("{field}.control[{j}]");
            let axis = control.axis.name();
            if !axes.insert(axis) {
                add(
                    format!("{field}.axis"),
                    format!("another control drives {axis}"),
                );
            }
            if !names.actions.contains(control.action.as_str()) {
                add(
                    format!("{field}.action"),
                    format!("no InputAction is named {}", control.action),
                );
            }
            if !control.rate.is_finite() {
                add(format!("{field}.rate"), "must be a finite number".into());
            }
            if !(control.smoothing.is_finite() && control.smoothing >= 0.0) {
                add(
                    format!("{field}.smoothing"),
                    format!("is {}, but must be 0 or more", control.smoothing),
                );
            }
            for (key, bound) in [("min", control.min), ("max", control.max)] {
                if bound.is_some_and(|b| !b.is_finite()) {
                    add(format!("{field}.{key}"), "must be a finite number".into());
                }
            }
            if let (Some(min), Some(max)) = (control.min, control.max)
                && min > max
            {
                add(format!("{field}.max"), format!("is {max}, below min {min}"));
            }
            let start = control.axis.start(entry);
            let below = control.min.is_some_and(|min| start < min);
            let above = control.max.is_some_and(|max| start > max);
            if below || above {
                add(
                    format!("{field}.axis"),
                    format!("{axis} starts at {start}, outside of min and max"),
                );
            }
        }
        found.push(Camera {
            name: entry.name.clone(),
            follow: entry.follow.clone(),
            position: entry.position,
            rotation: entry.rotation,
            turns: entry.turns,
            zoom: entry.zoom,
            controls: entry
                .control
                .iter()
                .map(|c| Control {
                    axis: c.axis,
                    action: c.action.clone(),
                    rate: c.rate,
                    min: c.min,
                    max: c.max,
                    smoothing: c.smoothing,
                })
                .collect(),
        });
    }
    found
}
