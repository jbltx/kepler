//! `block.toml`.

use std::fmt;

use kepler_content::Kind;
use kepler_protocol::Path;
use serde::Deserialize;
use toml::Value;

use crate::Refused;

/// The most bytes in a `block.toml`.
pub const MAX_MANIFEST: usize = 64 << 10;
/// The most entries that a block puts into lists of the game.
pub const MAX_INSERTS: usize = 32;
/// The most names that a block needs, of each sort.
const MAX_NEEDS: usize = 256;
/// The most letters in a name of a block. It is also a folder.
const MAX_NAME: usize = 40;
/// The most letters in a text for people.
const MAX_LINE: usize = 200;

/// What a block says about itself.
///
/// ```toml
/// name = "lava"
/// version = "1.0.0"
/// about = "Ground that burns whoever stands on it."
/// license = "MIT"
/// adds = ["entities/lava_burn_effect.yaml", "playtests/walk-into-lava.json"]
///
/// [needs]
/// attributes = ["Health"]
///
/// [[insert]]
/// into = "scene"
/// list = "regions"
/// value = { name = "LavaPit", shape = "Sphere", origin = [0, 0, 10], radius = 4 }
/// ```
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// Small letters, digits and `-`.
    pub name: String,
    pub version: Version,
    /// One sentence.
    pub about: String,
    pub license: String,
    pub needs: Needs,
    /// Its files, at the same path in the block and in the game.
    pub adds: Vec<Path>,
    pub inserts: Vec<Insert>,
}

/// Names that the game must have before.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct Needs {
    pub attributes: Vec<String>,
    pub tags: Vec<String>,
    pub input_actions: Vec<String>,
}

/// An entry for the end of a list in a document of the game.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Insert {
    pub into: Holder,
    /// A key of the document itself, such as `regions`.
    pub list: String,
    pub value: Value,
}

/// The documents that a block can put something into. A game has several of each, so the block
/// doesn't know their names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Holder {
    Controller,
    Scene,
}

impl Holder {
    #[must_use]
    pub fn kind(self) -> Kind {
        match self {
            Self::Controller => Kind::GameplayController,
            Self::Scene => Kind::Scene,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Controller => "controller",
            Self::Scene => "scene",
        }
    }
}

/// `major.minor.patch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub [u32; 3]);

impl Version {
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('.').map(|part| {
            let is_plain = part.bytes().all(|b| b.is_ascii_digit());
            let is_short = part == "0" || !part.starts_with('0');
            let number = part.parse().ok();
            number.filter(|_| is_plain && is_short)
        });
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(Self(version))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let [major, minor, patch] = self.0;
        write!(f, "{major}.{minor}.{patch}")
    }
}

/// The file before its texts are checked.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    name: String,
    version: String,
    about: String,
    license: String,
    adds: Vec<String>,
    #[serde(default)]
    needs: Needs,
    #[serde(default)]
    insert: Vec<Insert>,
}

/// Whether this can be the name of a block: a folder on every platform, and nothing that a command
/// line takes for an option.
pub(crate) fn is_name(name: &str) -> bool {
    let letters = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    name.len() <= MAX_NAME
        && name.starts_with(|c: char| c.is_ascii_lowercase())
        && name.chars().all(letters)
        && Path::parse(name).is_ok()
}

impl Manifest {
    /// # Errors
    /// If the text isn't a `block.toml`, or asks for something that no block may do. This doesn't
    /// look at the files that it names.
    pub fn parse(text: &str) -> Result<Self, Refused> {
        let refused = |why: String| Refused::one(format!("block.toml: {why}"));
        if text.len() > MAX_MANIFEST {
            let most = MAX_MANIFEST >> 10;
            return Err(refused(format!("it has more than {most} KiB")));
        }
        let written: Written = toml::from_str(text).map_err(|e| refused(e.message().into()))?;
        let mut problems = vec![];
        let mut wrong = |why: String| problems.push(format!("block.toml: {why}"));

        if !is_name(&written.name) {
            wrong(format!(
                "`name` starts with a small letter and has at most {MAX_NAME} small letters, \
                 digits and `-`"
            ));
        }
        let version = Version::parse(&written.version).unwrap_or_else(|| {
            wrong("`version` is three numbers, such as 1.0.0".into());
            Version([0; 3])
        });
        for (key, text) in [("about", &written.about), ("license", &written.license)] {
            let is_line = !text.trim().is_empty() && !text.chars().any(char::is_control);
            if !is_line || text.chars().count() > MAX_LINE {
                wrong(format!(
                    "`{key}` is one line of at most {MAX_LINE} characters"
                ));
            }
        }
        let needs = &written.needs;
        for (sort, names) in [
            ("attributes", &needs.attributes),
            ("tags", &needs.tags),
            ("inputActions", &needs.input_actions),
        ] {
            if names.len() > MAX_NEEDS {
                wrong(format!("`needs.{sort}` has more than {MAX_NEEDS} names"));
            }
        }
        if written.insert.len() > MAX_INSERTS {
            wrong(format!("it has more than {MAX_INSERTS} `insert`"));
        }
        for (i, insert) in written.insert.iter().take(MAX_INSERTS).enumerate() {
            let is_key =
                !insert.list.is_empty() && insert.list.bytes().all(|b| b.is_ascii_alphanumeric());
            if !is_key {
                wrong(format!("insert[{i}]: `list` is a key, such as `regions`"));
            }
            if !is_data(&insert.value) {
                wrong(format!(
                    "insert[{i}]: a document can't hold a date, or a number that isn't finite"
                ));
            }
        }
        if written.adds.len() > crate::MAX_FILES {
            wrong(format!("it adds more than {} files", crate::MAX_FILES));
        }
        let mut adds = vec![];
        for file in written.adds.iter().take(crate::MAX_FILES) {
            match Path::parse(file) {
                Err(why) => wrong(format!("`adds`: {why}")),
                Ok(path) if !path.pointer().is_empty() => {
                    wrong(format!("`adds`: {file:?} is a value, not a file"));
                }
                Ok(path) if !is_allowed(path.doc()) => wrong(format!(
                    "`adds`: a block only has .yaml, .yml and .json files in `entities/`, and \
                     .json files in `playtests/`. Not {file:?}. Scripts aren't supported yet"
                )),
                Ok(path) => adds.push(path),
            }
        }
        if adds.is_empty() && written.adds.is_empty() {
            wrong("`adds` is empty, so this block does nothing".into());
        }
        Refused::unless(
            problems,
            Self {
                name: written.name,
                version,
                about: written.about,
                license: written.license,
                needs: written.needs,
                adds,
                inserts: written.insert,
            },
        )
    }
}

/// These two folders hold only data that Kepler checks. Everything else in a project, such as a
/// build script, could run or change who may do what.
fn is_allowed(doc: &str) -> bool {
    // The exact letters: on some disks `Entities/` is another folder, which no game reads.
    let end = |ends: &[&str]| ends.iter().any(|end| doc.ends_with(end));
    doc.starts_with("entities/") && end(&[".yaml", ".yml", ".json"])
        || doc.starts_with("playtests/") && end(&[".json"])
}

fn is_data(value: &Value) -> bool {
    match value {
        Value::Datetime(_) => false,
        Value::Float(number) => number.is_finite(),
        Value::Array(items) => items.iter().all(is_data),
        Value::Table(map) => map.iter().all(|(_, value)| is_data(value)),
        Value::String(_) | Value::Integer(_) | Value::Boolean(_) => true,
    }
}
