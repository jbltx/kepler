//! The text of `project.toml`.

use crate::{MAX_PROJECT_FILE, PROJECT_FILE, Problem};
use serde::Deserialize;
use std::io::Read;
use std::path::Path;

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
}

#[derive(Clone, Copy, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Taker {
    Person,
    Agent,
}

impl File {
    pub fn read(folder: &Path) -> Result<Self, Problem> {
        let problem = |message: String| Problem {
            file: PROJECT_FILE.into(),
            field: String::new(),
            message,
        };
        let path = folder.join(PROJECT_FILE);
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .and_then(|f| f.take(MAX_PROJECT_FILE + 1).read_to_end(&mut bytes))
            .map_err(|e| problem(format!("can't be read: {e}")))?;
        if bytes.len() as u64 > MAX_PROJECT_FILE {
            return Err(problem(format!("has more than {MAX_PROJECT_FILE} bytes")));
        }
        let text = String::from_utf8(bytes).map_err(|e| problem(format!("isn't UTF-8: {e}")))?;
        toml::from_str(&text).map_err(|e| {
            let line = e
                .span()
                .map(|span| text[..span.start].lines().count().max(1));
            let at = line.map_or(String::new(), |l| format!("line {l}: "));
            problem(format!("{at}{}", e.message()))
        })
    }
}
