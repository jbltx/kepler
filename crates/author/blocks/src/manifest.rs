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
/// The most systems that a block brings.
pub const MAX_SYSTEMS: usize = 32;
/// The most parts that a system names, in `reads` and `writes` together.
const MAX_PARTS: usize = 64;
/// The most letters in the name of a system or a part.
const MAX_WORD: usize = 64;

/// The folders of a block, and the ends of the files that each one may hold. Each kind is text that
/// Kepler reads as data, code that only the cook step builds and the sandbox runs, or one of the
/// binary files of [`BINARY`]. A path in `systems/` is also `<crate>/Cargo.toml` or
/// `<crate>/src/...rs`, see [`is_allowed`].
pub const KINDS: [(&str, &[&str]); 10] = [
    ("entities/", &[".yaml", ".yml", ".json"]),
    ("playtests/", &[".json"]),
    ("systems/", &[".toml", ".rs"]),
    // A `.gltf` can name pictures beside it.
    ("models/", &[".gltf", ".glb", ".png", ".jpg"]),
    ("textures/", &[".png", ".jpg"]),
    ("sounds/", &[".wav", ".ogg"]),
    ("shaders/", &[".wgsl"]),
    ("render/", &[".toml", ".wgsl"]),
    ("ui/", &[".json"]),
    ("input/", &[".toml", ".json"]),
];

/// The ends of the files that are bytes and not text, with the bytes that each one starts with.
/// An update takes such a file whole from one side: it can't merge them.
pub const BINARY: [(&str, &[u8]); 5] = [
    (".glb", b"glTF"),
    (".png", b"\x89PNG\r\n\x1a\n"),
    (".jpg", &[0xFF, 0xD8, 0xFF]),
    (".wav", b"RIFF"),
    (".ogg", b"OggS"),
];

/// Whether a file of a block holds bytes and not text.
pub(crate) fn is_binary(doc: &str) -> bool {
    BINARY.iter().any(|(end, _)| doc.ends_with(end))
}

/// Why these bytes can't be the file that `doc` names by its end.
pub(crate) fn check_binary(doc: &str, bytes: &[u8]) -> Option<String> {
    let (end, start) = BINARY.iter().find(|(end, _)| doc.ends_with(end))?;
    let is_wave = *end != ".wav" || bytes.get(8..12) == Some(b"WAVE");
    (!bytes.starts_with(start) || !is_wave).then(|| format!("{doc}: it isn't a {} file", &end[1..]))
}

/// What a block says about itself.
///
/// ```toml
/// name = "acid"
/// version = "1.0.0"
/// about = "Ground that burns whoever stands on it."
/// license = "MIT"
/// adds = [
///     "entities/acid_burn_effect.yaml",
///     "playtests/walk-into-acid.json",
///     "systems/heat/Cargo.toml",
///     "systems/heat/src/lib.rs",
/// ]
///
/// [needs]
/// attributes = ["Health"]
///
/// [[insert]]
/// into = "scene"
/// list = "regions"
/// value = { name = "AcidPit", shape = "Sphere", origin = [0, 0, 10], radius = 4 }
///
/// [[system]]
/// name = "Heat"
/// crate = "heat"
/// reads = { components = ["Position"] }
/// writes = { components = ["Heat"] }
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
    /// The `kepler-sdk` systems of its crates in `systems/`, with the parts that they declare.
    pub systems: Vec<System>,
}

/// A system that a block brings. Nothing runs it while the block is added: the cook step builds its
/// crate, and it runs in the wasm sandbox until the project builds it natively for a release.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct System {
    /// As its `NAME` in the crate.
    pub name: String,
    /// The crate in `systems/<crate>/`.
    #[serde(rename = "crate")]
    pub krate: String,
    /// As its `READS`. A game adds these parts to its world.
    #[serde(default)]
    pub reads: Parts,
    /// As its `WRITES`.
    #[serde(default)]
    pub writes: Parts,
}

/// Parts of the world, by name.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Parts {
    pub components: Vec<String>,
    pub resources: Vec<String>,
}

impl Parts {
    fn names(&self) -> impl Iterator<Item = &String> {
        self.components.iter().chain(&self.resources)
    }
}

impl System {
    /// The files that its crate must have.
    #[must_use]
    pub fn needed(&self) -> [String; 2] {
        let folder = format!("systems/{}", self.krate);
        [
            format!("{folder}/Cargo.toml"),
            format!("{folder}/src/lib.rs"),
        ]
    }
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
    #[serde(default)]
    system: Vec<System>,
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
                    "`adds`: {file:?} isn't a file that a block may have. It may have {}, and in \
                     `systems/` only `<crate>/Cargo.toml` and `<crate>/src/` files",
                    allowed()
                )),
                Ok(path) => adds.push(path),
            }
        }
        if adds.is_empty() && written.adds.is_empty() {
            wrong("`adds` is empty, so this block does nothing".into());
        }
        check_systems(&written.system, &adds, &mut wrong);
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
                systems: written.system,
            },
        )
    }
}

/// The folders of [`KINDS`] hold only data that Kepler checks, and code that runs only in the
/// sandbox. Everything else in a project, such as a build script or a binary that a shell runs,
/// could run while it is added or change who may do what.
pub(crate) fn is_allowed(doc: &str) -> bool {
    // The exact letters: on some disks `Entities/` is another folder, which no game reads.
    let Some((folder, ends)) = KINDS.iter().find(|(folder, _)| doc.starts_with(folder)) else {
        return false;
    };
    if !ends.iter().any(|end| doc.ends_with(end)) {
        return false;
    }
    match doc.strip_prefix(*folder) {
        // Cargo runs a `build.rs` next to `Cargo.toml`, so no Rust file is outside of `src/`.
        Some(rest) if *folder == "systems/" => match rest.split_once('/') {
            Some((krate, file)) => {
                is_name(krate)
                    && (file == "Cargo.toml" || file.starts_with("src/") && file.ends_with(".rs"))
            }
            None => false,
        },
        _ => true,
    }
}

fn allowed() -> String {
    let kinds = KINDS
        .iter()
        .map(|(folder, ends)| format!("{} in `{folder}`", ends.join(" ")));
    kinds.collect::<Vec<_>>().join(", ")
}

/// A name that Rust and the SDK take for a system or a part.
fn is_word(word: &str) -> bool {
    word.len() <= MAX_WORD
        && word.starts_with(|c: char| c.is_ascii_alphabetic())
        && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn check_systems(systems: &[System], adds: &[Path], wrong: &mut impl FnMut(String)) {
    if systems.len() > MAX_SYSTEMS {
        wrong(format!("it has more than {MAX_SYSTEMS} `system`"));
    }
    let has = |file: &str| adds.iter().any(|path| path.doc() == file);
    let mut names = std::collections::BTreeSet::new();
    for (i, system) in systems.iter().take(MAX_SYSTEMS).enumerate() {
        if !is_word(&system.name) {
            wrong(format!(
                "system[{i}]: `name` is a word of at most {MAX_WORD} letters, digits and `_`"
            ));
        } else if !names.insert(system.name.as_str()) {
            wrong(format!(
                "system[{i}]: there is another system `{}`",
                system.name
            ));
        }
        if !is_name(&system.krate) {
            wrong(format!(
                "system[{i}]: `crate` is the name of a folder in `systems/`"
            ));
        } else {
            for file in system.needed().iter().filter(|file| !has(file)) {
                wrong(format!("system[{i}]: `adds` has no {file}"));
            }
        }
        let parts: Vec<_> = system.reads.names().chain(system.writes.names()).collect();
        if parts.len() > MAX_PARTS {
            wrong(format!("system[{i}]: it names more than {MAX_PARTS} parts"));
        }
        for part in parts.iter().take(MAX_PARTS).filter(|part| !is_word(part)) {
            wrong(format!(
                "system[{i}]: {part:?} isn't the name of a part, a word of letters, digits and `_`"
            ));
        }
    }
    // A crate that no system names would be code that nobody knows how to run.
    let crates = adds.iter().filter_map(|path| {
        let rest = path.doc().strip_prefix("systems/")?;
        Some(rest.split_once('/')?.0)
    });
    let crates: std::collections::BTreeSet<_> = crates.collect();
    for krate in crates {
        if !systems.iter().any(|system| system.krate == krate) {
            wrong(format!("`systems/{krate}/` has no `system` that runs it"));
        }
    }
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
