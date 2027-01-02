//! What a project brings to be seen and heard: the models of its figure map, with the clips of its
//! animation states, and its sound table with its files. Nothing here knows a game (decision 0012):
//! each comes from the files that `presentation` names, joined with the tables of its blocks.

use crate::figure::{Character, HIPS};
use kepler_anim::{Model, States};
use kepler_audio::Sounds;
use kepler_content::Files;
use kepler_project::{Extra, Project, Shows};
use std::path::Path;
use std::sync::Arc;

/// The states of a project that writes none: every model rests.
const RESTING: &str = "rest = \"rest\"\n[[state]]\nname = \"rest\"\n";

/// The model of each figure of [`Project::figures`], in its order, with the clips of its states.
#[derive(Clone, Debug)]
pub struct Models {
    pub characters: Vec<Arc<Character>>,
    /// The model of each of [`Project::marks`], in its order. `None` for one that shows a screen.
    pub marks: Vec<Option<Arc<Character>>>,
}

impl Models {
    /// Reads each model of the figure map of `project`, with its clips from other files and their
    /// markers, in `folder` of `files`. A `.gltf` file may name other files beside it.
    ///
    /// # Errors
    /// A file that isn't there or can't be read, states that don't parse, or a clip that doesn't fit
    /// the model or that no state plays.
    pub fn load_in(files: &dyn Files, project: &Project, folder: &Path) -> Result<Self, String> {
        let text = project.state_table.as_deref().unwrap_or(RESTING);
        let mut characters = vec![];
        for figure in &project.figures {
            let states = States::new(&with_clips(text, &figure.clips)?)?;
            let model = model(files, folder, &figure.model)?;
            let markers = markers(files, folder, figure.markers.as_deref())?;
            // A wrong marker file is the one to name.
            let blame = figure.markers.as_ref().unwrap_or(&figure.model);
            let mut character = Character::of_model(model, markers.as_deref(), &states)
                .map_err(|e| format!("{}: {e}", folder.join(blame).display()))?;
            for extra in &figure.extra {
                character = with_extra(files, folder, character, extra).map_err(|e| {
                    let file = folder.join(&figure.model);
                    format!("{}: the extra clip {}: {e}", file.display(), extra.clip)
                })?;
            }
            characters.push(Arc::new(character));
        }
        let states = States::new(text)?;
        let mut marks = vec![];
        for mark in &project.marks {
            let Shows::Model { model: path, .. } = &mark.shows else {
                marks.push(None);
                continue;
            };
            let model = model(files, folder, path)?;
            let character = Character::of_model(model, None, &states)
                .map_err(|e| format!("{}: {e}", folder.join(path).display()))?;
            marks.push(Some(Arc::new(character)));
        }
        Ok(Self { characters, marks })
    }
}

fn model(files: &dyn Files, folder: &Path, path: &Path) -> Result<Model, String> {
    let file = folder.join(path);
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let bytes = read(files, &file).map_err(|e| failed(&e))?;
    let beside = file.parent().unwrap_or(folder);
    Model::from_gltf(&bytes, |uri| {
        read(files, &beside.join(uri)).map_err(|e| format!("{uri}: {e}"))
    })
    .map_err(|e| failed(&e))
}

/// The text of a marker file, if the figure map names one.
fn markers(
    files: &dyn Files,
    folder: &Path,
    path: Option<&Path>,
) -> Result<Option<String>, String> {
    let Some(path) = path else {
        return Ok(None);
    };
    let file = folder.join(path);
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let bytes = read(files, &file).map_err(|e| failed(&e))?;
    String::from_utf8(bytes).map(Some).map_err(|e| failed(&e))
}

fn with_extra(
    files: &dyn Files,
    folder: &Path,
    character: Character,
    extra: &Extra,
) -> Result<Character, String> {
    let has = &character.model.clips;
    if let Some(own) = has.iter().find(|clip| clip.is_named(&extra.clip)) {
        return Err(format!("the model has the clip {} already", own.name));
    }
    let hips = |model: &Model| (model.nodes.iter()).any(|n| n.name.as_deref() == Some(HIPS));
    if extra.in_place && !hips(&character.model) {
        return Err(format!("in_place needs a bone named {HIPS}"));
    }
    let from = model(files, folder, &extra.model)?;
    let markers = markers(files, folder, extra.markers.as_deref())?;
    // A wrong marker file is the one to name.
    let blame = folder.join(extra.markers.as_ref().unwrap_or(&extra.model));
    let character = character
        .with_clip_of(&extra.clip, &from, markers.as_deref(), extra.in_place)
        .map_err(|e| format!("{}: {e}", blame.display()))?;
    let (clips, at) = (&character.clips, character.model.clips.len() - 1);
    let plays = |doing| clips.has(doing) && clips.get(doing) == Some(at);
    if !clips.states().iter().any(plays) {
        return Err("no state plays it: see clips in the figure map and in the states".into());
    }
    Ok(character)
}

/// The text of a states file where each state of `clips` plays those clip names instead of its
/// own, as the figure map says for one model.
pub(crate) fn with_clips(
    text: &str,
    clips: &std::collections::BTreeMap<String, Vec<String>>,
) -> Result<String, String> {
    if clips.is_empty() {
        return Ok(text.to_owned());
    }
    let mut file: toml::Table = toml::from_str(text).map_err(|e| format!("states.toml: {e}"))?;
    if let Some(toml::Value::Array(states)) = file.get_mut("state") {
        for state in states.iter_mut().filter_map(toml::Value::as_table_mut) {
            let name = state.get("name").and_then(toml::Value::as_str);
            if let Some(names) = name.and_then(|name| clips.get(name)) {
                let names = names.iter().cloned().map(toml::Value::String).collect();
                state.insert("clips".into(), toml::Value::Array(names));
            }
        }
    }
    Ok(file.to_string())
}

/// The sound table of a project and the files that it names, or none.
pub struct Table {
    pub sounds: Sounds,
    /// By the names in `sounds`. A file that isn't there yet plays its placeholder.
    pub files: &'static kepler_audio::Files,
}

impl Table {
    /// The sound table of `project`, with those of its blocks, in `folder` of `files`. Each file is
    /// relative to `folder`, and stays while the program runs, as the device plays it.
    ///
    /// # Errors
    /// If the table doesn't parse, or a file that is there can't be read.
    pub fn load_in(files: &dyn Files, project: &Project, folder: &Path) -> Result<Self, String> {
        let Some(text) = &project.sound_table else {
            return Ok(Self {
                sounds: Sounds::default(),
                files: &[],
            });
        };
        let sounds = Sounds::new(text)?;
        let mut found = vec![];
        for sound in sounds.iter() {
            let file = folder.join(&sound.file);
            match read(files, &file) {
                Ok(bytes) => {
                    let name: &'static str = Box::leak(sound.file.clone().into_boxed_str());
                    found.push((name, &*Box::leak(bytes.into_boxed_slice())));
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(format!("{}: {e}", file.display())),
            }
        }
        Ok(Self {
            sounds,
            files: Box::leak(found.into_boxed_slice()),
        })
    }
}

/// Far more than a model or a sound of a game needs.
const MOST_BYTES: u64 = 1 << 30;

fn read(files: &dyn Files, path: &Path) -> std::io::Result<Vec<u8>> {
    files.read_whole(path, MOST_BYTES)
}
