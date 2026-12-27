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
/// canonical folder of this workspace, and `folder` is canonical too. The profile is release, with what `checked` took from the
/// script's own.
///
/// Of each crate it copies what a build of its library reads: the manifest and `src`. So a build
/// folder anywhere else in the engine is left out, also the one that `folder` is in.
pub fn write(
    folder: &Path,
    engine: &Path,
    package: &Package,
    checked: &Checked,
) -> Result<(), Error> {
    // The copy would hold itself, again and again. Both paths are canonical, so no link hides it.
    let sources = package
        .engine
        .iter()
        .map(|part| engine.join(part).join("src"));
    if let Some(source) = sources
        .into_iter()
        .find(|source| folder.starts_with(source))
    {
        return Err(Error::Io(format!(
            "the build folder is inside {}, which cook copies. Use another one",
            source.display()
        )));
    }
    let copy = folder.join(ENGINE);
    fs::create_dir_all(&copy)?;
    fs::copy(engine.join("Cargo.toml"), copy.join("Cargo.toml"))?;
    for part in &package.engine {
        let (from, to) = (engine.join(part), copy.join(part));
        copy_folder(&from.join("src"), &to.join("src"))?;
        fs::copy(from.join("Cargo.toml"), to.join("Cargo.toml"))?;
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

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// An engine with only an SDK, a script, and what cook knows about them.
    fn engine(name: &str) -> (PathBuf, Package, Checked) {
        let root = std::env::temp_dir().join(format!("kepler-stage-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("sdk/src/deep")).unwrap();
        for file in [
            "Cargo.toml",
            "Cargo.lock",
            "sdk/Cargo.toml",
            "sdk/src/lib.rs",
            "sdk/src/deep/mod.rs",
        ] {
            fs::write(root.join(file), "").unwrap();
        }
        let root = fs::canonicalize(root).unwrap();
        let package = Package {
            library: "x".into(),
            source: root.join("src"),
            name: "x".into(),
            version: "0.0.0".into(),
            edition: "2024".into(),
            sdk: "kepler-sdk".into(),
            folder: root.clone(),
            file: root.join("src/lib.rs"),
            engine: vec!["sdk".into()],
            registry: vec![],
            root: root.clone(),
        };
        let checked = Checked {
            dep_info: PathBuf::new(),
            opt_level: "3".into(),
            overflow_checks: false,
        };
        (root, package, checked)
    }

    #[test]
    fn leaves_out_a_build_folder_in_the_engine() {
        let (root, package, checked) = engine("inside");
        let build = root.join("sdk/examples/combat/target/kepler-cook");
        fs::create_dir_all(&build).unwrap();
        // A link that goes round.
        #[cfg(unix)]
        std::os::unix::fs::symlink("..", root.join("sdk/src/up")).unwrap();
        let folder = build.join("stage");
        write(&folder, &root, &package, &checked).unwrap();
        let list = |path: &str| {
            let entries = fs::read_dir(folder.join(path)).unwrap();
            let mut names: Vec<_> = entries.map(|e| e.unwrap().file_name()).collect();
            names.sort();
            names
        };
        assert_eq!(list("engine/sdk"), ["Cargo.toml", "src"]);
        assert_eq!(list("engine/sdk/src"), ["deep", "lib.rs"]);
        assert_eq!(list("engine/sdk/src/deep"), ["mod.rs"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refuses_a_build_folder_in_the_source_that_it_copies() {
        let (root, package, checked) = engine("source");
        for build in ["sdk/src", "sdk/src/target/kepler-cook"] {
            let folder = root.join(build).join("stage");
            let error = write(&folder, &root, &package, &checked).unwrap_err();
            assert!(error.to_string().contains("Use another one"), "{error}");
            assert!(!folder.exists());
        }
        // Only its name begins the same.
        write(&root.join("sdk/src2"), &root, &package, &checked).unwrap();
        fs::remove_dir_all(root).unwrap();
    }
}
