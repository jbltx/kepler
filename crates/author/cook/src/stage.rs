//! The workspace that cook builds a script in.
//!
//! Cargo gives rustc paths and a hash of each crate's folder. Both get into the wasm: in the text
//! of a panic, `file!()`, symbol names and `TypeId`. Relative to this workspace, every crate has
//! the same folder on every machine: `script`, and `engine/` for a copy of the SDK. The script's
//! own files stay where they are, and rustc writes `script` for their folder.

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    Error,
    check::{Checked, Package},
};

/// Where the copy of the SDK and of what it needs from the engine is, in the workspace.
pub const ENGINE: &str = "engine";

/// Writes the workspace of `package` at `folder`. `engine` is the folder of this workspace. Both are
/// canonical. The profile is release, with what `checked` took from the script's own.
///
/// Of each crate it copies what a build of its library reads: the manifest and `src`. So a build
/// folder anywhere else in the engine is left out, also the one that `folder` is in.
///
/// Nothing may stay from another script, so anything else in `folder` goes. A file whose bytes are
/// the same stays as it is, with its date: Cargo then reuses what it built of the SDK, instead of
/// building it again at each cook.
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
    let mut files = Files::new();
    let copy = Path::new(ENGINE);
    files.insert(
        copy.join("Cargo.toml"),
        fs::read(engine.join("Cargo.toml"))?,
    );
    for part in &package.engine {
        let (from, to) = (engine.join(part), copy.join(part));
        copy_folder(&from.join("src"), &to.join("src"), &mut files)?;
        files.insert(to.join("Cargo.toml"), fs::read(from.join("Cargo.toml"))?);
    }
    // The same versions as Clippy's passes. Cargo removes what it doesn't need.
    let lock = fs::read(package.root.join("Cargo.lock"))?;
    files.insert("Cargo.lock".into(), lock);
    // A number, or a letter in quotes.
    let level = match checked.opt_level.parse::<u8>() {
        Ok(level) => level.to_string(),
        Err(_) => text(&checked.opt_level),
    };
    let workspace = format!(
        "[workspace]\nmembers = [\"script\"]\nexclude = [\"{ENGINE}\"]\nresolver = \"3\"\n\n\
         [profile.release]\nopt-level = {level}\noverflow-checks = {}\ndebug = false\n",
        checked.overflow_checks
    );
    files.insert("Cargo.toml".into(), workspace.into_bytes());
    let script = format!(
        "[package]\nname = {}\nversion = {}\nedition = {}\n\n[lib]\nname = {}\npath = {}\n\n\
         [dependencies]\n{} = {{ package = \"kepler-sdk\", path = \"../{ENGINE}/sdk\" }}\n",
        text(&package.name),
        text(&package.version),
        text(&package.edition),
        text(&package.library),
        path(&package.file)?,
        text(&package.sdk),
    );
    files.insert(Path::new("script").join("Cargo.toml"), script.into_bytes());
    sync(folder, &files)
}

/// The files of the workspace, by their path in it, with their bytes.
type Files = BTreeMap<PathBuf, Vec<u8>>;

/// Makes `folder` hold `files` and nothing else. It never follows a link: a link goes, as the engine
/// has none.
fn sync(folder: &Path, files: &Files) -> Result<(), Error> {
    match fs::symlink_metadata(folder) {
        Ok(found) if found.is_dir() => prune(folder, Path::new(""), files)?,
        Ok(_) => remove(folder)?,
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    for (path, bytes) in files {
        let to = folder.join(path);
        if let Some(parent) = to.parent() {
            fs::create_dir_all(parent)?;
        }
        if fs::read(&to).ok().as_ref() != Some(bytes) {
            // A new file, not new bytes in the old one: a hard link would change a file outside.
            match fs::remove_file(&to) {
                Err(e) if e.kind() != ErrorKind::NotFound => return Err(e.into()),
                _ => fs::write(&to, bytes)?,
            }
        }
    }
    Ok(())
}

/// Removes what is under `folder`, at `path` in the workspace, and isn't one of `files` or a folder
/// of one.
fn prune(folder: &Path, path: &Path, files: &Files) -> Result<(), Error> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (at, inner) = (entry.path(), path.join(entry.file_name()));
        // The type of the entry itself, not of what a link points at.
        let kind = entry.file_type()?;
        if kind.is_dir()
            && files
                .keys()
                .any(|file| file.starts_with(&inner) && *file != inner)
        {
            prune(&at, &inner, files)?;
        } else if kind.is_dir() {
            fs::remove_dir_all(&at)?;
        } else if !(kind.is_file() && files.contains_key(&inner)) {
            remove(&at)?;
        }
    }
    Ok(())
}

/// Removes a file or a link. Windows removes a link to a folder as a folder.
fn remove(path: &Path) -> Result<(), Error> {
    Ok(fs::remove_file(path).or_else(|_| fs::remove_dir(path))?)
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
fn copy_folder(from: &Path, to: &Path, files: &mut Files) -> Result<(), Error> {
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        let path = entry.path();
        if entry.file_type()?.is_dir() {
            copy_folder(&path, &to.join(entry.file_name()), files)?;
        } else if path.is_file() {
            files.insert(to.join(entry.file_name()), fs::read(&path)?);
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

    /// The date of a file: it stays when its bytes do, so that Cargo builds nothing again.
    fn date(path: &Path) -> std::time::SystemTime {
        fs::metadata(path).unwrap().modified().unwrap()
    }

    #[test]
    fn a_hard_link_keeps_the_file_outside() {
        let (root, package, checked) = engine("hard-link");
        let folder = root.join("target/stage");
        write(&folder, &root, &package, &checked).unwrap();
        let (outside, staged) = (root.join("outside"), folder.join("Cargo.toml"));
        let made = fs::read(&staged).unwrap();
        fs::write(&outside, "mine").unwrap();
        fs::remove_file(&staged).unwrap();
        fs::hard_link(&outside, &staged).unwrap();
        write(&folder, &root, &package, &checked).unwrap();
        assert_eq!(fs::read(&outside).unwrap(), b"mine");
        assert_eq!(fs::read(&staged).unwrap(), made);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keeps_what_is_the_same_and_nothing_else() {
        let (root, package, checked) = engine("again");
        let folder = root.join("target/stage");
        write(&folder, &root, &package, &checked).unwrap();
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        for file in [
            "engine/sdk/src/lib.rs",
            "engine/sdk/src/deep/mod.rs",
            "Cargo.toml",
        ] {
            let file = fs::File::options().write(true).open(folder.join(file));
            file.unwrap().set_modified(long_ago).unwrap();
        }
        // What another script left, and what somebody put there.
        fs::write(folder.join("engine/sdk/src/old.rs"), "").unwrap();
        fs::create_dir_all(folder.join("engine/old/src")).unwrap();
        fs::write(folder.join("engine/old/src/lib.rs"), "").unwrap();
        let outside = root.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep"), "mine").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, folder.join("engine/link")).unwrap();
            // A link in place of a folder that it writes.
            fs::remove_dir_all(folder.join("script")).unwrap();
            std::os::unix::fs::symlink(&outside, folder.join("script")).unwrap();
        }
        fs::write(root.join("sdk/src/deep/mod.rs"), "pub fn new() {}").unwrap();

        write(&folder, &root, &package, &checked).unwrap();
        assert_eq!(date(&folder.join("engine/sdk/src/lib.rs")), long_ago);
        assert_eq!(date(&folder.join("Cargo.toml")), long_ago);
        let changed = folder.join("engine/sdk/src/deep/mod.rs");
        assert_ne!(date(&changed), long_ago);
        assert_eq!(fs::read_to_string(changed).unwrap(), "pub fn new() {}");
        for gone in ["engine/sdk/src/old.rs", "engine/old", "engine/link"] {
            assert!(fs::symlink_metadata(folder.join(gone)).is_err(), "{gone}");
        }
        assert!(
            !fs::symlink_metadata(folder.join("script"))
                .unwrap()
                .is_symlink()
        );
        assert!(folder.join("script/Cargo.toml").is_file());
        let mut outside: Vec<_> = fs::read_dir(&outside)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        outside.sort();
        assert_eq!(outside, ["keep"]);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn replaces_a_file_or_a_link_in_place_of_the_workspace() {
        let (root, package, checked) = engine("file");
        let folder = root.join("stage");
        fs::write(&folder, "not a folder").unwrap();
        write(&folder, &root, &package, &checked).unwrap();
        assert!(folder.join("engine/sdk/src/lib.rs").is_file());
        #[cfg(unix)]
        {
            let outside = root.join("outside");
            fs::create_dir_all(&outside).unwrap();
            let link = root.join("linked");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            write(&link, &root, &package, &checked).unwrap();
            assert!(link.join("Cargo.toml").is_file());
            assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        }
        fs::remove_dir_all(root).unwrap();
    }
}
