//! A block that was read and checked.

use std::{collections::BTreeMap, path::Path};

use kepler_content::{Format, check};
use kepler_protocol::playtest::Script;
use saphyr_parser::{Event, Parser};

use crate::folder::{self, Kind};
use crate::game::Names;
use crate::{Manifest, Refused};

/// The most files that a block adds.
pub const MAX_FILES: usize = 256;
/// The most bytes in one of its files.
pub const MAX_FILE: usize = 1 << 20;
/// The most bytes in all of them.
pub const MAX_TOTAL: usize = 8 << 20;

pub(crate) const MANIFEST: &str = "block.toml";
const KB: &str = "KB.md";
/// The files that aren't in `adds`. The last one is optional.
const OWN: [&str; 3] = [MANIFEST, KB, "LICENSE"];

/// Everything in it is checked: the names, the sizes and the form of each document. Whether it fits
/// a game is another question, see [`add`](crate::add).
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub(crate) manifest: Manifest,
    /// All files with their texts, also `block.toml`.
    pub(crate) files: BTreeMap<String, String>,
}

impl Block {
    /// Reads the folder of a block. It opens no link, and takes a bounded amount of memory.
    ///
    /// # Errors
    /// If the folder can't be read, or isn't a block that can be used.
    pub fn read(folder: &Path) -> Result<Self, Refused> {
        if folder::kind(folder).map_err(Refused::one)? != Some(Kind::Folder) {
            return Err(Refused::one("this isn't a folder"));
        }
        // Each file can be in a few folders of its own.
        let entries = folder::list(folder, "", 4 * MAX_FILES).map_err(Refused::one)?;
        let links = entries.iter().filter(|(_, kind)| *kind == Kind::Other);
        let links = links.map(|(name, _)| format!("{name:?} is a link or a device, not a file"));
        Refused::unless(links.collect(), ())?;

        let mut files = BTreeMap::new();
        let mut total = 0;
        for (name, _) in entries.iter().filter(|(_, kind)| *kind == Kind::File) {
            let text = folder::read(folder, name, MAX_FILE).map_err(Refused::one)?;
            total += text.len();
            if total > MAX_TOTAL {
                return Err(too_much());
            }
            files.insert(name.clone(), text);
        }
        Self::from_files(files)
    }

    /// The same for files in memory, by their path in the block.
    ///
    /// # Errors
    /// If they aren't a block that can be used.
    pub fn from_files(files: BTreeMap<String, String>) -> Result<Self, Refused> {
        let manifest = files.get(MANIFEST);
        let manifest = manifest.ok_or_else(|| Refused::one("it has no block.toml"))?;
        let manifest = Manifest::parse(manifest)?;
        if files.values().map(String::len).sum::<usize>() > MAX_TOTAL {
            return Err(too_much());
        }

        let mut problems = vec![];
        if !files.contains_key(KB) {
            problems.push(format!("it has no {KB}, which says how to use it"));
        }
        let mut names = Names::default();
        for path in &manifest.adds {
            let doc = path.doc();
            if let Err(why) = names.add(doc) {
                problems.push(format!("`adds`: {why}"));
            }
            match files.get(doc) {
                None => problems.push(format!("`adds` has {doc}, and there is no such file")),
                Some(text) if text.len() > MAX_FILE => {
                    problems.push(format!("{doc}: it has more than {MAX_FILE} bytes"));
                }
                Some(text) => check_file(doc, text, &mut problems),
            }
        }
        let known =
            |name: &str| OWN.contains(&name) || manifest.adds.iter().any(|path| path.doc() == name);
        let unknown = files.keys().filter(|name| !known(name));
        problems.extend(unknown.map(|name| format!("{name:?} isn't in `adds`")));
        Refused::unless(problems, Self { manifest, files })
    }

    #[must_use]
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The files that go into the game, with their texts.
    pub(crate) fn added(&self) -> impl Iterator<Item = (&str, &str)> {
        let files = self.files.iter();
        files
            .filter(|(name, _)| !OWN.contains(&name.as_str()))
            .map(|(name, text)| (name.as_str(), text.as_str()))
    }
}

fn too_much() -> Refused {
    Refused::one(format!("it has more than {} MiB", MAX_TOTAL >> 20))
}

fn check_file(name: &str, text: &str, problems: &mut Vec<String>) {
    if !name.starts_with("entities/") {
        problems.extend(check_resource(name, text));
        return;
    }
    let format = Format::of(name).unwrap_or(Format::Yaml);
    // The hub can't edit such a document. They can also make a small text very large.
    if format == Format::Yaml && has_anchors(text) {
        problems.push(format!("{name}: a block can't use anchors and aliases"));
        return;
    }
    let report = check(name, text, format);
    problems.extend(report.problems.iter().map(ToString::to_string));
}

/// Why a file of a block outside of `entities/` can't be what its path says. Rust and WGSL are text
/// that only the cook step and the renderer read, so any UTF-8 is fine here.
pub(crate) fn check_resource(name: &str, text: &str) -> Option<String> {
    if name.starts_with("playtests/") {
        let why = serde_json::from_str::<Script>(text).err()?;
        return Some(format!("{name}: it isn't a playtest: {why}"));
    }
    if name.ends_with(".json") || name.ends_with(".gltf") {
        let why = serde_json::from_str::<serde_json::Value>(text).err()?;
        return Some(format!("{name}: it isn't JSON: {why}"));
    }
    if !name.ends_with(".toml") {
        return None;
    }
    let table = match text.parse::<toml::Table>() {
        Ok(table) => table,
        Err(why) => return Some(format!("{name}: it isn't TOML: {}", why.message())),
    };
    let is_manifest = name.starts_with("systems/") && name.ends_with("/Cargo.toml");
    // The cook step refuses these too, but a block says at once that it has none.
    let runs = |table: &toml::Table| {
        let package = table.get("package").and_then(toml::Value::as_table);
        let lib = table.get("lib").and_then(toml::Value::as_table);
        package.is_some_and(|package| package.contains_key("build"))
            || lib.is_some_and(|lib| lib.contains_key("proc-macro"))
            || table.contains_key("build-dependencies")
    };
    (is_manifest && runs(&table)).then(|| {
        format!(
            "{name}: a system's crate has no build script, build dependencies or proc macro: \
             they would run on the machine that builds it"
        )
    })
}

/// Until the first error, which [`check`] reports.
fn has_anchors(text: &str) -> bool {
    let events = Parser::new_from_str(text).map_while(Result::ok);
    events.into_iter().any(|(event, _)| match event {
        Event::Alias(_) => true,
        Event::Scalar(_, _, anchor, _)
        | Event::SequenceStart(anchor, _)
        | Event::MappingStart(anchor, _) => anchor != 0,
        _ => false,
    })
}
