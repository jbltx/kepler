//! The text of `project.toml`.

use crate::{MAX_PROJECT_FILE, PROJECT_FILE, Problem};
use kepler_content::{Entry, Files};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use std::collections::BTreeMap;
use std::path::Path;
use toml::de::{DeTable, DeValue};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct File {
    pub name: String,
    #[serde(default)]
    pub documents: Vec<String>,
    #[serde(default)]
    pub input: Vec<String>,
    #[serde(default)]
    pub blocks: Vec<BlockEntry>,
    #[serde(default)]
    pub tick: Vec<String>,
    #[serde(default)]
    pub presentation: Presentation,
    #[serde(default)]
    pub roles: Vec<RoleEntry>,
    #[serde(default)]
    pub bodies: Vec<BodyEntry>,
    #[serde(default)]
    pub starts: Vec<StartEntry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct StartEntry {
    pub scene: String,
    pub placement: String,
    pub components: BTreeMap<String, Vec<f64>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BodyEntry {
    pub placement: String,
    pub shape: ShapeName,
    pub radius: Option<f64>,
    pub half: Option<[f64; 3]>,
    pub length: Option<f64>,
    pub motion: MotionName,
    pub velocity: Option<[f64; 3]>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum ShapeName {
    Sphere,
    Box,
    Capsule,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum MotionName {
    Static,
    Dynamic,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct BlockEntry {
    pub name: String,
    pub path: String,
    pub code: Option<String>,
    #[serde(default)]
    pub systems: Vec<String>,
}

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub(crate) struct Presentation {
    pub screens: Vec<String>,
    pub render: Option<String>,
    pub presets: Option<String>,
    pub sounds: Option<String>,
    pub states: Option<String>,
    pub models: Vec<String>,
    pub textures: Vec<String>,
    pub figures: Option<String>,
    pub cameras: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct RoleEntry {
    pub name: String,
    pub seats: Option<u32>,
    pub takers: Option<Vec<Taker>>,
    #[serde(default)]
    pub sets: Vec<String>,
    #[serde(default)]
    pub actions: Vec<String>,
    #[serde(default)]
    pub controls: Vec<String>,
    pub camera: Option<String>,
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Taker {
    Person,
    Agent,
}

impl File {
    pub fn read(files: &dyn Files, folder: &Path) -> Result<Self, Problem> {
        read_toml(files, folder, PROJECT_FILE)
    }
}

/// Reads the TOML file at `shown`, relative to `folder`, with no more than [`MAX_PROJECT_FILE`]
/// bytes. A problem names the file, and the field where the text goes wrong.
pub(crate) fn read_toml<T: DeserializeOwned>(
    files: &dyn Files,
    folder: &Path,
    shown: &str,
) -> Result<T, Problem> {
    let problem = |message: String| Problem {
        file: shown.into(),
        field: String::new(),
        message,
    };
    let path = folder.join(shown);
    // A link could lead out of the project, and a pipe could keep the read waiting.
    match files.entry(&path) {
        Ok(Entry::Link) => {
            return Err(problem(
                "is a symbolic link, which could lead out of the project".into(),
            ));
        }
        Ok(Entry::File) => {}
        Ok(_) => return Err(problem("isn't a file".into())),
        Err(e) => return Err(problem(format!("can't be read: {e}"))),
    }
    let bytes = files
        .read(&path, MAX_PROJECT_FILE + 1)
        .map_err(|e| problem(format!("can't be read: {e}")))?;
    if bytes.len() as u64 > MAX_PROJECT_FILE {
        return Err(problem(format!("has more than {MAX_PROJECT_FILE} bytes")));
    }
    let text = String::from_utf8(bytes).map_err(|e| problem(format!("isn't UTF-8: {e}")))?;
    toml::from_str(&text).map_err(|e| {
        let at = e.span().map(|span| span.start.min(text.len()));
        let line = at.map(|at| text[..at].matches('\n').count() + 1);
        Problem {
            file: shown.into(),
            field: at.map(|at| field_at(&text, at)).unwrap_or_default(),
            message: format!(
                "{}{}",
                line.map_or(String::new(), |l| format!("line {l}: ")),
                e.message()
            ),
        }
    })
}

/// The path of the key or value of `text` at byte `at`, such as `roles[0].seats`. Empty if the
/// text doesn't parse, or `at` is outside of every key and value.
fn field_at(text: &str, at: usize) -> String {
    let Ok(table) = DeTable::parse(text) else {
        return String::new();
    };
    find_in_table(table.get_ref(), at).unwrap_or_default()
}

fn find_in_table(table: &DeTable<'_>, at: usize) -> Option<String> {
    table.iter().find_map(|(key, value)| {
        let name = key.get_ref().to_string();
        match find_in_value(value.get_ref(), at) {
            Some(inner) if inner.starts_with('[') => Some(format!("{name}{inner}")),
            Some(inner) => Some(format!("{name}.{inner}")),
            None => (key.span().contains(&at) || value.span().contains(&at)).then_some(name),
        }
    })
}

fn find_in_value(value: &DeValue<'_>, at: usize) -> Option<String> {
    match value {
        DeValue::Table(table) => find_in_table(table, at),
        DeValue::Array(array) => {
            array
                .iter()
                .enumerate()
                .find_map(|(i, item)| match find_in_value(item.get_ref(), at) {
                    Some(inner) if inner.starts_with('[') => Some(format!("[{i}]{inner}")),
                    Some(inner) => Some(format!("[{i}].{inner}")),
                    None => item.span().contains(&at).then(|| format!("[{i}]")),
                })
        }
        _ => None,
    }
}
