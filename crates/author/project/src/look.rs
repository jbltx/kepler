//! How a project is seen: its figure map, which says what draws each entity, and its camera
//! rigs, which say how input moves each camera. Nothing here is a camera mode: a view from
//! behind or from above is a rig that a project writes.

use crate::file::read_toml;
use crate::{Problem, name_rule, paths, tables, valid_name};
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
    /// A file with the markers of the first clip of `model`, such as where its feet are planted.
    /// Also among `presentation.models`. Without one, the model's own clip says it.
    pub markers: Option<PathBuf>,
    /// How much bigger the model is drawn than it is written. More than 0.
    pub scale: f32,
    /// From the middle of the body to the origin of the model, in metres, turned as the model is.
    /// Most characters have their origin between their feet, half a body below the middle.
    pub offset: [f32; 3],
    pub turns: Faces,
    /// Clips from other files, for the same bones.
    pub extra: Vec<Extra>,
    /// For an animation state of `presentation.states`, the names of its clip in this model,
    /// the first one that the model has first. A state that isn't here uses the clips of
    /// `states.toml`.
    pub clips: BTreeMap<String, Vec<String>>,
}

/// Something shown with the entities that match, besides their figure: under them, over them or
/// around them. Each one that matches is shown.
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    /// Never a region.
    pub with: Drawn,
    pub shows: Shows,
    /// From the middle of the body, in metres, along the axes of the world: a mark stays upright,
    /// however the entity turns.
    pub offset: [f32; 3],
}

/// What a [`Mark`] shows. The files are relative to the project.
#[derive(Clone, Debug, PartialEq)]
pub enum Shows {
    /// A model, as [`Figure::model`], in the clip of the rest state, this much bigger than it is
    /// written.
    Model { model: PathBuf, scale: f32 },
    /// A screen document with the values of the entity, over the point of the mark.
    Screen(PathBuf),
}

/// Where a [`Figure`] faces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Faces {
    /// As the body is turned: a ball rolls.
    #[default]
    Body,
    /// Upright, and along the way it goes: a character walks.
    Way,
}

/// The first clip of another file, which a [`Figure`] plays as one of its own.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Extra {
    /// The name that the states know it by.
    pub clip: String,
    /// The file, as [`Figure::model`].
    pub model: PathBuf,
    /// Keeps the hips where the clip starts them, for a clip that steps away: the game says where
    /// a character is.
    pub in_place: bool,
    /// The markers of this clip, as [`Figure::markers`].
    pub markers: Option<PathBuf>,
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
    /// Every region of a scene with this name. The model is stretched over it: what the model has
    /// from -1 to 1 along each axis goes from one side of the region to the other.
    Region(String),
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

/// What `follow` says for a camera that goes along with the entity of the seat that watches it,
/// as `own/...` in a screen is that entity.
pub const OWN: &str = "own";

/// A camera, and the input actions that move it.
#[derive(Clone, Debug, PartialEq)]
pub struct Camera {
    pub name: String,
    /// A placement instance or a controller that the camera goes along with, or [`OWN`] for the
    /// entity of the seat. `None` for a camera that stays where it is put.
    pub follow: Option<String>,
    /// The entities that the camera keeps in the picture, instead of following one.
    pub frame: Option<Frame>,
    /// Where it is at the start: from the origin without `follow`, else from what it follows,
    /// turned as that is. With `frame`, only its way from the middle of what it frames counts.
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

impl Camera {
    /// Whether it goes along with the entity of the seat that watches it, and not a named one.
    #[must_use]
    pub fn follows_own(&self) -> bool {
        self.follow.as_deref() == Some(OWN)
    }
}

/// What a camera keeps in the picture: it looks at their middle, from the way of its `position`,
/// and moves back until all fit.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// Placement instances and controllers. A controller counts each entity that it drives.
    pub names: Vec<String>,
    /// The nearest and the farthest the camera goes from their middle.
    pub distance: [f32; 2],
    /// How far around each one the picture still shows, in the units of the world.
    pub margin: f32,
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
    #[serde(default)]
    mark: Vec<MarkEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkEntry {
    instance: Option<String>,
    controller: Option<String>,
    tag: Option<String>,
    model: Option<String>,
    screen: Option<String>,
    scale: Option<f32>,
    #[serde(default)]
    offset: [f32; 3],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FigureEntry {
    instance: Option<String>,
    controller: Option<String>,
    tag: Option<String>,
    region: Option<String>,
    model: String,
    markers: Option<String>,
    #[serde(default = "one")]
    scale: f32,
    #[serde(default)]
    offset: [f32; 3],
    #[serde(default)]
    turns: Faces,
    #[serde(default)]
    extra: Vec<ExtraEntry>,
    #[serde(default)]
    clips: BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExtraEntry {
    clip: String,
    model: String,
    #[serde(default)]
    in_place: bool,
    markers: Option<String>,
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
    frame: Vec<String>,
    distance: Option<[f32; 2]>,
    margin: Option<f32>,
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

/// Only the names that the documents and the figure map share with the states: `kepler-anim`
/// reads and checks the rest of the file.
#[derive(Deserialize)]
struct StatesFile {
    #[serde(default)]
    state: Vec<StateEntry>,
}

#[derive(Deserialize)]
struct StateEntry {
    name: String,
    when: Option<toml::Value>,
}

/// The files of the look, read but not yet checked against the documents.
pub(crate) struct Read<'a> {
    /// The project's own first, then those of its blocks, each with the block's folder.
    figures: Vec<(String, Option<PathBuf>, FiguresFile)>,
    cameras: Vec<(String, CamerasFile)>,
    /// The states of the joined states, if there are any and a figure map can name them.
    states: Option<BTreeSet<String>>,
    /// Each file of states, to check what it asks of an entity.
    whens: Vec<(String, StatesFile)>,
    models: Vec<PathBuf>,
    files: &'a dyn Files,
    folder: PathBuf,
}

/// Reads the figure map and the camera rigs that `presentation` names, and those in the folders of
/// `blocks`. Each one is a path that was found. `states` is the text of the joined states, and
/// `state_files` the files that they come from.
#[allow(clippy::too_many_arguments)] // Each is one file or list that the look reads.
pub(crate) fn read<'a>(
    files: &'a dyn Files,
    folder: &Path,
    figures: Option<&Path>,
    cameras: Option<&Path>,
    states: Option<&str>,
    state_files: &[PathBuf],
    models: &[PathBuf],
    blocks: &[PathBuf],
    problems: &mut Vec<Problem>,
) -> Read<'a> {
    let mut all_figures: Vec<_> = take(files, folder, figures, problems)
        .map(|(file, figures)| (file, None, figures))
        .into_iter()
        .collect();
    let mut all_cameras: Vec<_> = take(files, folder, cameras, problems).into_iter().collect();
    for block in blocks {
        let table = tables::of_block(files, folder, block, "figures.toml", problems);
        let found = take(files, folder, table.as_deref(), problems);
        all_figures.extend(found.map(|(file, figures)| (file, Some(block.clone()), figures)));
        let table = tables::of_block(files, folder, block, "cameras.toml", problems);
        all_cameras.extend(take(files, folder, table.as_deref(), problems));
    }
    // Only a figure map names states. The joined text comes from tables that parse.
    let states = states.filter(|_| !all_figures.is_empty());
    let states = states.and_then(|text| toml::from_str::<StatesFile>(text).ok());
    let states = states.map(|file| file.state.into_iter().map(|s| s.name).collect());
    // The join told what is wrong with a file that doesn't read.
    let whens = state_files.iter().filter_map(|path| {
        let shown = paths::shown(path);
        let file = read_toml(files, folder, &shown).ok()?;
        Some((shown, file))
    });
    let whens = whens.collect();
    let (figures, cameras) = (all_figures, all_cameras);
    Read {
        figures,
        cameras,
        states,
        whens,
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
    pub attributes: &'a BTreeSet<&'a str>,
    pub abilities: &'a BTreeSet<&'a str>,
    pub regions: &'a BTreeSet<&'a str>,
    pub actions: &'a BTreeSet<&'a str>,
}

/// Checks the figure map and the camera rigs against the documents and the other files.
pub(crate) fn check(
    read: Read<'_>,
    names: &Names<'_>,
    problems: &mut Vec<Problem>,
) -> (Vec<Figure>, Vec<Mark>, Vec<Camera>) {
    for (file, states) in &read.whens {
        check_whens(file, states, names, problems);
    }
    // What each file draws or names, so that another one can't as well.
    let mut drawn = BTreeMap::new();
    let (mut figures, mut marks) = (vec![], vec![]);
    for (file, block, found) in &read.figures {
        let one = (file.as_str(), block.as_deref());
        figures.extend(check_figures(
            one, found, &read, names, &mut drawn, problems,
        ));
        marks.extend(check_marks(one, found, &read, names, problems));
    }
    let mut seen = BTreeMap::new();
    let mut cameras = vec![];
    for (file, found) in &read.cameras {
        cameras.extend(check_cameras(file, found, names, &mut seen, problems));
    }
    (figures, marks, cameras)
}

/// The message for a name that a table shares with another one, or with another entry of its own.
fn again(what: String, here: &str, other: &str, same: &str) -> String {
    if here == other {
        same.to_owned()
    } else {
        format!("{what} is also in {other}: rename one of them")
    }
}

/// The tags, the abilities and the attributes that the states ask for must be there, as a state with a typo would
/// never play.
fn check_whens(file: &str, states: &StatesFile, names: &Names<'_>, problems: &mut Vec<Problem>) {
    let mut add = |field: String, message: String| {
        problems.push(Problem {
            file: file.into(),
            field,
            message,
        });
    };
    for (i, state) in states.state.iter().enumerate() {
        let Some(when) = state.when.as_ref().and_then(toml::Value::as_table) else {
            continue;
        };
        let tags = when.get("tags").and_then(toml::Value::as_array);
        for (j, tag) in tags.into_iter().flatten().enumerate() {
            if let Some(tag) = tag.as_str().filter(|tag| !names.tags.contains(tag)) {
                let field = format!("state[{i}].when.tags[{j}]");
                add(field, format!("no tag is named {tag}"));
            }
        }
        for (key, known, missing) in [
            ("runs", names.abilities, "no ability is named"),
            ("loses", names.attributes, "no attribute is named"),
        ] {
            let name = when.get(key).and_then(toml::Value::as_str);
            if let Some(name) = name.filter(|name| !known.contains(name)) {
                add(
                    format!("state[{i}].when.{key}"),
                    format!("{missing} {name}"),
                );
            }
        }
    }
}

/// The path of a model file that a figure names, if it is there: one of `presentation.models`, or
/// of its block's own folder, and then relative to that.
fn figure_file(
    path: &str,
    field: &str,
    block: Option<&Path>,
    read: &Read<'_>,
    add: &mut impl FnMut(String, String),
) -> Option<PathBuf> {
    let file = own_file(path, field, block, read, add)?;
    if block.is_none() && !read.models.iter().any(|m| file.starts_with(m)) {
        add(
            field.into(),
            format!("{path} isn't one of presentation.models"),
        );
    }
    Some(file)
}

/// The path of a file that a figure map names, if it is there: of the project, or of the block's
/// own folder, and then relative to that.
fn own_file(
    path: &str,
    field: &str,
    block: Option<&Path>,
    read: &Read<'_>,
    add: &mut impl FnMut(String, String),
) -> Option<PathBuf> {
    let file = match block {
        Some(block) if paths::is_plain(path) => block.join(path),
        Some(_) => {
            let rule = "must be a path inside the block's folder, relative, with / and without \
                        . or ..";
            add(field.into(), format!("{path:?} {rule}"));
            return None;
        }
        None => PathBuf::from(path),
    };
    let mut local = crate::Problems::default();
    let there = paths::file(
        read.files,
        &read.folder,
        &paths::shown(&file),
        field,
        &mut local,
    );
    for problem in local.0 {
        add(problem.field, problem.message);
    }
    there.map(|_| file)
}

/// Checks what an entry of `field` names it by: with exactly one of the keys of `picks`, each with
/// what it holds. `None` if it isn't one of them.
fn picked<'n>(
    field: &str,
    picks: &[(&'static str, &'n Option<String>)],
    what: &str,
    names: &Names<'_>,
    add: &mut impl FnMut(String, String),
) -> Option<(&'static str, &'n str, bool)> {
    let mut given = (picks.iter()).filter_map(|(key, name)| Some((*key, name.as_deref()?)));
    let (Some((key, name)), None) = (given.next(), given.next()) else {
        let keys: Vec<&str> = picks.iter().map(|(key, _)| *key).collect();
        let (last, first) = keys.split_last()?;
        let keys = format!("{} or {last}", first.join(", "));
        add(field.into(), format!("{what} with exactly one of {keys}"));
        return None;
    };
    let (known, missing) = match key {
        "instance" => (names.instances, "no placement instance is named"),
        "controller" => (names.controllers, "no controller is named"),
        "region" => (names.regions, "no region is named"),
        _ => (names.tags, "no tag is named"),
    };
    let is_known = known.contains(name);
    if !is_known {
        add(format!("{field}.{key}"), format!("{missing} {name}"));
    }
    Some((key, name, is_known))
}

fn drawn_by(key: &str, name: &str) -> Drawn {
    let name = name.to_owned();
    match key {
        "instance" => Drawn::Instance(name),
        "controller" => Drawn::Controller(name),
        "region" => Drawn::Region(name),
        _ => Drawn::Tag(name),
    }
}

fn check_scale(scale: f32, field: &str, add: &mut impl FnMut(String, String)) {
    if !(scale.is_finite() && scale > 0.0) {
        add(
            format!("{field}.scale"),
            format!("is {scale}, but must be more than 0"),
        );
    }
}

fn check_marks(
    (file, block): (&str, Option<&Path>),
    marks: &FiguresFile,
    read: &Read<'_>,
    names: &Names<'_>,
    problems: &mut Vec<Problem>,
) -> Vec<Mark> {
    let mut add = |field: String, message: String| {
        problems.push(Problem {
            file: file.into(),
            field,
            message,
        });
    };
    let mut found = vec![];
    for (i, entry) in marks.mark.iter().enumerate() {
        let field = format!("mark[{i}]");
        let picks = [
            ("instance", &entry.instance),
            ("controller", &entry.controller),
            ("tag", &entry.tag),
        ];
        let pick = picked(&field, &picks, "says what it goes with,", names, &mut add);
        if entry.offset.iter().any(|v| !v.is_finite()) {
            add(format!("{field}.offset"), "must hold finite numbers".into());
        }
        let shows = match (&entry.model, &entry.screen) {
            (Some(model), None) => {
                let scale = entry.scale.unwrap_or(1.0);
                check_scale(scale, &field, &mut add);
                figure_file(model, &format!("{field}.model"), block, read, &mut add)
                    .map(|model| Shows::Model { model, scale })
            }
            (None, Some(screen)) => {
                if entry.scale.is_some() {
                    add(format!("{field}.scale"), "is only for a model".into());
                }
                own_file(screen, &format!("{field}.screen"), block, read, &mut add)
                    .map(Shows::Screen)
            }
            _ => {
                add(
                    field,
                    "says what it shows with exactly one of model or screen".into(),
                );
                None
            }
        };
        if let (Some((key, name, _)), Some(shows)) = (pick, shows) {
            found.push(Mark {
                with: drawn_by(key, name),
                shows,
                offset: entry.offset,
            });
        }
    }
    found
}

fn check_figures<'n>(
    (file, block): (&str, Option<&Path>),
    figures: &'n FiguresFile,
    read: &Read<'_>,
    names: &Names<'_>,
    drawn: &mut BTreeMap<(&'static str, &'n str), String>,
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
    for (i, entry) in figures.figure.iter().enumerate() {
        let field = format!("figure[{i}]");
        let picks = [
            ("instance", &entry.instance),
            ("controller", &entry.controller),
            ("tag", &entry.tag),
            ("region", &entry.region),
        ];
        let pick = picked(&field, &picks, "names what it draws", names, &mut add);
        let Some((key, name, is_known)) = pick else {
            continue;
        };
        if is_known {
            if let Some(other) = drawn.get(&(key, name)) {
                let same = format!("another figure draws the {key} {name}");
                let what = format!("a figure of the {key} {name}");
                add(format!("{field}.{key}"), again(what, file, other, &same));
            } else {
                drawn.insert((key, name), file.to_owned());
            }
        }
        let draws = drawn_by(key, name);
        let mut file_of = |path: &str, field: String| {
            figure_file(path, &field, block, read, &mut add).unwrap_or_default()
        };
        let model = file_of(&entry.model, format!("{field}.model"));
        let markers =
            (entry.markers.as_ref()).map(|markers| file_of(markers, format!("{field}.markers")));
        let mut extra: Vec<Extra> = vec![];
        for (j, one) in entry.extra.iter().enumerate() {
            let field = format!("{field}.extra[{j}]");
            extra.push(Extra {
                clip: one.clip.clone(),
                model: file_of(&one.model, format!("{field}.model")),
                in_place: one.in_place,
                markers: (one.markers.as_ref())
                    .map(|markers| file_of(markers, format!("{field}.markers"))),
            });
        }
        for (j, one) in entry.extra.iter().enumerate() {
            let field = format!("{field}.extra[{j}].clip");
            if one.clip.trim().is_empty() {
                add(field, "is empty".into());
            } else if (entry.extra[..j].iter()).any(|o| o.clip.eq_ignore_ascii_case(&one.clip)) {
                add(field, format!("another extra clip is named {}", one.clip));
            }
        }
        if entry.offset.iter().any(|v| !v.is_finite()) {
            add(format!("{field}.offset"), "must hold finite numbers".into());
        }
        check_scale(entry.scale, &field, &mut add);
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
            model,
            markers,
            scale: entry.scale,
            offset: entry.offset,
            turns: entry.turns,
            extra,
            clips: entry.clips.clone(),
        });
    }
    found
}

/// The nearest and the farthest a framing camera goes, and the margin, without `distance` and
/// `margin`.
const DISTANCE: [f32; 2] = [2.0, 50.0];
const MARGIN: f32 = 1.0;

/// The [`Frame`] of a camera, if it frames anything, with what is wrong with its fields.
fn check_frame(
    entry: &CameraEntry,
    field: &str,
    names: &Names<'_>,
    add: &mut impl FnMut(String, String),
) -> Option<Frame> {
    if entry.frame.is_empty() {
        for (key, set) in [
            ("distance", entry.distance.is_some()),
            ("margin", entry.margin.is_some()),
        ] {
            if set {
                add(
                    format!("{field}.{key}"),
                    "only a camera that frames something has one: add frame, or leave it out"
                        .into(),
                );
            }
        }
        return None;
    }
    if entry.follow.is_some() {
        add(
            format!("{field}.frame"),
            "a camera follows one entity or frames several, not both: leave out follow or frame"
                .into(),
        );
    }
    for (i, name) in entry.frame.iter().enumerate() {
        if !names.entities.contains(name.as_str()) {
            add(
                format!("{field}.frame[{i}]"),
                format!("no placement instance or controller is named {name}: name one"),
            );
        }
    }
    if entry.position == [0.0; 3] {
        add(
            format!("{field}.position"),
            "is the way the camera looks at what it frames from, so it can't be [0, 0, 0]".into(),
        );
    }
    let distance = entry.distance.unwrap_or(DISTANCE);
    let [near, far] = distance;
    if !(near.is_finite() && far.is_finite() && near > 0.0 && near <= far) {
        add(
            format!("{field}.distance"),
            format!(
                "is [{near}, {far}], but must be the nearest and the farthest: finite, more than 0, \
                 the nearest first"
            ),
        );
    }
    let margin = entry.margin.unwrap_or(MARGIN);
    if !(margin.is_finite() && margin >= 0.0) {
        add(
            format!("{field}.margin"),
            format!("is {margin}, but must be 0 or more"),
        );
    }
    Some(Frame {
        names: entry.frame.clone(),
        distance,
        margin,
    })
}

fn check_cameras<'n>(
    file: &str,
    cameras: &'n CamerasFile,
    names: &Names<'_>,
    seen: &mut BTreeMap<&'n str, String>,
    problems: &mut Vec<Problem>,
) -> Vec<Camera> {
    let mut add = |field: String, message: String| {
        problems.push(Problem {
            file: file.into(),
            field,
            message,
        });
    };
    let mut found = Vec::new();
    for (i, entry) in cameras.camera.iter().enumerate() {
        let field = format!("camera[{i}]");
        if !valid_name(&entry.name) {
            add(format!("{field}.name"), name_rule(&entry.name));
        } else if let Some(other) = seen.get(entry.name.as_str()) {
            let same = format!("another camera is named {}", entry.name);
            let what = format!("the camera {}", entry.name);
            add(format!("{field}.name"), again(what, file, other, &same));
        } else {
            seen.insert(entry.name.as_str(), file.to_owned());
        }
        if entry.follow.as_deref() == Some(OWN) && names.entities.contains(OWN) {
            add(
                format!("{field}.follow"),
                format!(
                    "{OWN:?} is the entity of the seat, but a placement instance or controller is \
                     named {OWN} too: rename it"
                ),
            );
        } else if let Some(follow) = &entry.follow
            && follow != OWN
            && !names.entities.contains(follow.as_str())
        {
            add(
                format!("{field}.follow"),
                format!(
                    "no placement instance or controller is named {follow}: name one, or \
                     {OWN:?} for the entity of the seat"
                ),
            );
        }
        let frame = check_frame(entry, &field, names, &mut add);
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
            frame,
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
