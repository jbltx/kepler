//! The workspace that cook builds a script in.
//!
//! Cargo gives rustc paths and a hash of each crate's folder. Both get into the wasm: in the text
//! of a panic, `file!()`, symbol names and `TypeId`. Relative to this workspace, every crate has
//! the same folder on every machine: `script`, and `engine/` for a copy of the SDK. The script's
//! own files stay where they are, and rustc writes `script` for their folder.

use std::{ffi::OsString, fs, path::Path};

use serde_json::Value;

use crate::{
    Error,
    check::{Checked, Package},
};

/// Where the copy of the SDK and of what it needs from the engine is, in the workspace.
pub const ENGINE: &str = "engine";

/// Writes the workspace of `package` at `folder`, which doesn't exist yet. `engine` is the
/// canonical folder of this workspace. The profile is release, with what `checked` took from the
/// script's own.
pub fn write(
    folder: &Path,
    engine: &Path,
    package: &Package,
    checked: &Checked,
) -> Result<(), Error> {
    let copy = folder.join(ENGINE);
    fs::create_dir_all(&copy)?;
    fs::copy(engine.join("Cargo.toml"), copy.join("Cargo.toml"))?;
    for part in &package.engine {
        copy_folder(&engine.join(part), &copy.join(part))?;
    }
    // The same versions as Clippy's passes. Cargo removes what it doesn't need.
    fs::copy(package.root.join("Cargo.lock"), folder.join("Cargo.lock"))?;
    // A number, or a letter in quotes.
    let level = match checked.opt_level.parse::<u8>() {
        Ok(level) => level.to_string(),
        Err(_) => text(&checked.opt_level),
    };
    fs::write(
        folder.join("Cargo.toml"),
        format!(
            "[workspace]\nmembers = [\"script\"]\nexclude = [\"{ENGINE}\"]\nresolver = \"3\"\n\n\
             [profile.release]\nopt-level = {level}\noverflow-checks = {}\ndebug = false\n",
            checked.overflow_checks
        ),
    )?;
    let script = folder.join("script");
    fs::create_dir(&script)?;
    fs::write(
        script.join("Cargo.toml"),
        format!(
            "[package]\nname = {}\nversion = {}\nedition = {}\n\n[lib]\nname = {}\npath = {}\n\n\
             [dependencies]\n{} = {{ package = \"kepler-sdk\", path = \"../{ENGINE}/sdk\" }}\n",
            text(&package.name),
            text(&package.version),
            text(&package.edition),
            text(&package.library),
            path(&package.file)?,
            text(&package.sdk),
        ),
    )?;
    Ok(())
}

/// The flags that hide the folders outside the workspace, as cargo takes them from the environment:
/// the script's, and those of crates from the registry, which are in cargo's home. Cargo keeps
/// these flags out of its hashes.
pub fn flags(package: &Package) -> OsString {
    let registry = package.registry.iter().map(|folder| {
        let name = folder.file_name().unwrap_or_default();
        (folder, Path::new("registry").join(name))
    });
    let mut flags = OsString::new();
    for (from, to) in registry.chain([(&package.folder, "script".into())]) {
        if !flags.is_empty() {
            flags.push("\x1f");
        }
        flags.push("--remap-path-prefix=");
        flags.push(from);
        flags.push("=");
        flags.push(to);
    }
    flags
}

/// A string in TOML. JSON writes it the same way.
fn text(text: &str) -> String {
    Value::from(text).to_string()
}

fn path(path: &Path) -> Result<String, Error> {
    path.to_str()
        .map(text)
        .ok_or_else(|| Error::Io(format!("{}: not UTF-8", path.display())))
}

/// Without links to folders, as the engine has none.
fn copy_folder(from: &Path, to: &Path) -> Result<(), Error> {
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            copy_folder(&path, &to.join(entry.file_name()))?;
        } else if path.is_file() {
            fs::copy(&path, to.join(entry.file_name()))?;
        }
    }
    Ok(())
}
