//! A block that was read and checked.

use std::{collections::BTreeMap, path::Path};

use kepler_content::{Format, check};
use kepler_protocol::playtest::Script;
use saphyr_parser::{Event, Parser};

use crate::folder::{self, Kind};
use crate::game::Names;
use crate::manifest::{check_binary, is_binary};
use crate::{Manifest, Refused};

/// The most files that a block adds.
pub const MAX_FILES: usize = 256;
/// The most bytes in one of its files.
pub const MAX_FILE: usize = 1 << 20;
/// The most bytes in all of them.
pub const MAX_TOTAL: usize = 8 << 20;

pub(crate) const MANIFEST: &str = "block.toml";
const KB: &str = "KB.md";
/// The tables that a block may have of its own: its sounds, its animation states, its figure map and
/// its camera rigs. They stay in its folder, and a project joins each with its own. Their paths are
/// relative to that folder.
pub const TABLES: [&str; 4] = ["sounds.toml", "states.toml", "figures.toml", "cameras.toml"];
/// The files that aren't in `adds`. All but the first two are optional.
const OWN: [&str; 7] = [
    MANIFEST, KB, "LICENSE", TABLES[0], TABLES[1], TABLES[2], TABLES[3],
];

/// Everything in it is checked: the names, the sizes and the form of each document. Whether it fits
/// a game is another question, see [`add`](crate::add).
#[derive(Clone, Debug, PartialEq)]
pub struct Block {
    pub(crate) manifest: Manifest,
    /// All text files with their texts, also `block.toml`.
    pub(crate) files: BTreeMap<String, String>,
    /// The files of [`BINARY`](crate::BINARY), such as models, pictures and sounds.
    pub(crate) bytes: BTreeMap<String, Vec<u8>>,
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

        let (mut files, mut bytes) = (BTreeMap::new(), BTreeMap::new());
        let mut total = 0;
        for (name, _) in entries.iter().filter(|(_, kind)| *kind == Kind::File) {
            if is_binary(name) {
                let read = folder::read_bytes(folder, name, MAX_FILE).map_err(Refused::one)?;
                total += read.len();
                bytes.insert(name.clone(), read);
            } else {
                let text = folder::read(folder, name, MAX_FILE).map_err(Refused::one)?;
                total += text.len();
                files.insert(name.clone(), text);
            }
            if total > MAX_TOTAL {
                return Err(too_much());
            }
        }
        Self::from_parts(files, bytes)
    }

    /// The same for files in memory, by their path in the block.
    ///
    /// # Errors
    /// If they aren't a block that can be used.
    pub fn from_files(files: BTreeMap<String, String>) -> Result<Self, Refused> {
        Self::from_parts(files, BTreeMap::new())
    }

    /// The same with the files of [`BINARY`](crate::BINARY) apart, as bytes.
    ///
    /// # Errors
    /// If they aren't a block that can be used.
    pub fn from_parts(
        files: BTreeMap<String, String>,
        bytes: BTreeMap<String, Vec<u8>>,
    ) -> Result<Self, Refused> {
        let manifest = files.get(MANIFEST);
        let manifest = manifest.ok_or_else(|| Refused::one("it has no block.toml"))?;
        let manifest = Manifest::parse(manifest)?;
        let total = files.values().map(String::len).sum::<usize>()
            + bytes.values().map(Vec::len).sum::<usize>();
        if total > MAX_TOTAL {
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
            if is_binary(doc) {
                match bytes.get(doc) {
                    None => problems.push(format!("`adds` has {doc}, and there is no such file")),
                    Some(read) if read.len() > MAX_FILE => {
                        problems.push(format!("{doc}: it has more than {MAX_FILE} bytes"));
                    }
                    Some(read) => problems.extend(check_binary(doc, read)),
                }
                continue;
            }
            match files.get(doc) {
                None => problems.push(format!("`adds` has {doc}, and there is no such file")),
                Some(text) if text.len() > MAX_FILE => {
                    problems.push(format!("{doc}: it has more than {MAX_FILE} bytes"));
                }
                Some(text) => check_file(doc, text, &mut problems),
            }
        }
        for (name, text) in files
            .iter()
            .filter(|(name, _)| TABLES.contains(&name.as_str()))
        {
            if let Err(why) = text.parse::<toml::Table>() {
                problems.push(format!("{name}: it isn't TOML: {}", why.message()));
            }
        }
        let known =
            |name: &str| OWN.contains(&name) || manifest.adds.iter().any(|path| path.doc() == name);
        let unknown = files.keys().chain(bytes.keys()).filter(|name| !known(name));
        problems.extend(unknown.map(|name| format!("{name:?} isn't in `adds`")));
        // From memory a file can come in the wrong map.
        let wrong = files.keys().filter(|name| is_binary(name) && known(name));
        problems.extend(wrong.map(|name| format!("{name}: it holds bytes, not text")));
        let wrong = bytes.keys().filter(|name| !is_binary(name) && known(name));
        problems.extend(wrong.map(|name| format!("{name}: it holds text, not bytes")));
        Refused::unless(
            problems,
            Self {
                manifest,
                files,
                bytes,
            },
        )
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

    /// The same for the files of bytes. All of them go into the game.
    pub(crate) fn added_bytes(&self) -> impl Iterator<Item = (&str, &[u8])> {
        let files = self.bytes.iter();
        files.map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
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
    if !is_manifest {
        return None;
    }
    if runs_when_built(&table) {
        return Some(format!(
            "{name}: a system's crate has no build script, build dependencies or proc macro: \
             they would run on the machine that builds it"
        ));
    }
    let other = foreign_dependency(&table)?;
    Some(format!(
        "{name}: a system's crate depends on `kepler-sdk` only, not {other:?}: another crate \
         could bring a build script or a proc macro"
    ))
}

/// Cargo takes both spellings of each of these.
const BUILD_DEPENDENCIES: [&str; 2] = ["build-dependencies", "build_dependencies"];
const DEPENDENCIES: [&str; 3] = ["dependencies", "dev-dependencies", "dev_dependencies"];
/// Cargo still takes `[project]` for `[package]`.
const PACKAGES: [&str; 2] = ["package", "project"];
/// The kinds of library that Cargo builds without running any of its code.
const LIBRARIES: [&str; 4] = ["lib", "rlib", "cdylib", "staticlib"];

/// The top of a `Cargo.toml` and each of its `[target.'cfg(...)']` tables, which can each have
/// their own dependencies.
fn scopes(table: &toml::Table) -> impl Iterator<Item = &toml::Table> {
    let targets = table.get("target").and_then(toml::Value::as_table);
    let targets = targets.into_iter().flat_map(toml::Table::values);
    std::iter::once(table).chain(targets.filter_map(toml::Value::as_table))
}

/// Whether Cargo would run code of this crate while it builds it. The cook step refuses these too,
/// but a block says at once that it has none. `false` turns a build script or a proc macro off.
fn runs_when_built(table: &toml::Table) -> bool {
    let is_on = |table: Option<&toml::Value>, keys: &[&str]| {
        let table = table.and_then(toml::Value::as_table);
        let value = keys.iter().find_map(|key| table?.get(*key));
        value.is_some_and(|value| value.as_bool() != Some(false))
    };
    let lib = table.get("lib");
    let kinds = lib.and_then(|lib| lib.get("crate-type").or_else(|| lib.get("crate_type")));
    let is_library =
        |kind: &toml::Value| kind.as_str().is_some_and(|kind| LIBRARIES.contains(&kind));
    scopes(table).any(|scope| {
        BUILD_DEPENDENCIES
            .iter()
            .any(|key| scope.contains_key(*key))
    }) || PACKAGES
        .iter()
        .any(|key| is_on(table.get(*key), &["build"]))
        || is_on(lib, &["proc-macro", "proc_macro"])
        || kinds.is_some_and(|kinds| {
            !kinds
                .as_array()
                .is_some_and(|kinds| kinds.iter().all(is_library))
        })
}

/// A crate other than `kepler-sdk` that this one depends on, under any name, or a table that
/// puts another crate in its place. The only `kepler-sdk` is the game's, which `workspace = true`
/// names: a `git`, `path` or `registry` could bring another crate of that name. A crate that is
/// its own workspace, or names one, could say where the game's comes from.
fn foreign_dependency(table: &toml::Table) -> Option<String> {
    if let Some(key) = ["patch", "replace", "workspace"]
        .into_iter()
        .find(|key| table.contains_key(*key))
    {
        return Some(format!("[{key}]"));
    }
    let packages = PACKAGES.iter().filter_map(|key| table.get(*key));
    if packages
        .into_iter()
        .any(|package| package.get("workspace").is_some())
    {
        return Some("`workspace` of [package]".to_owned());
    }
    let lists =
        scopes(table).flat_map(|scope| DEPENDENCIES.iter().filter_map(|key| scope.get(*key)));
    let mut entries = lists.filter_map(toml::Value::as_table).flatten();
    entries.find_map(|(key, value)| {
        let package = value.get("package").and_then(toml::Value::as_str);
        let name = package.unwrap_or(key);
        if name != "kepler-sdk" {
            return Some(name.to_owned());
        }
        let from_workspace = value.as_table().is_some_and(|value| {
            value.len() == 1 && value.get("workspace").and_then(toml::Value::as_bool) == Some(true)
        });
        (!from_workspace).then(|| format!("{key} other than {{ workspace = true }}"))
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
