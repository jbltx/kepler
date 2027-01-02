//! Opens a project from its folder on disk, with its blocks' code cooked here or linked into this
//! program. A browser does neither: see `web.rs`.

use super::{ProjectShow, Scripts, loaded_in, scripts_of, shown_in};
use crate::presented::Table;
use kepler_content::Disk;
use kepler_project::Project;
use kepler_script::Script;
use kepler_ui::Screen;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The systems of a project's blocks as native code, by block: what `kepler build` links into the
/// player of a project. Each comes with the hash of the block's module as `kepler play` cooks it,
/// which names the code in the header of a replay as the wasm sandbox does: a replay of other code
/// is refused, and one of the same code plays in both.
pub type Natives = &'static [(&'static str, kepler_sdk::Script, u64)];

/// The value of an environment variable, if it is set.
pub(super) type Var<'a> = dyn Fn(&str) -> Option<std::ffi::OsString> + 'a;

/// Names the folder where the player cooks, as it does for `kepler play`.
const CACHE: &str = "KEPLER_CACHE";

/// The project in `folder`, ready to show from `seed` with the models of its figure map, its
/// screens and its sound table. Each block with systems brings its code: a wasm file, or a script
/// crate that is cooked here.
///
/// # Errors
/// What is wrong with the project, its code, its models, its screens or its sounds.
pub fn open(folder: &Path, seed: u64) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    open_with(folder, seed, &|name| std::env::var_os(name))
}

/// [`open`], with `var` for the environment's variables.
pub(super) fn open_with(
    folder: &Path,
    seed: u64,
    var: &Var<'_>,
) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    let project = loaded(folder)?;
    let scripts = wasm_scripts(folder, &project, var)?;
    shown(folder, project, scripts, seed)
}

/// The project in `folder`, as [`open`] gives it, but with the systems of its blocks from
/// `natives`, linked into this program, instead of their code. Both give the same state for the
/// same inputs: the runtime can't tell them apart.
///
/// # Errors
/// What is wrong with the project or its screens, or a block with systems that `natives` lacks.
pub fn open_native(
    folder: &Path,
    seed: u64,
    natives: Natives,
) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    let project = loaded(folder)?;
    let mut linked = BTreeMap::new();
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some((_, script, hash)) = natives.iter().find(|(name, ..)| *name == block.name) else {
            return Err(format!(
                "the block `{}` has systems, but its code isn't linked into this player: run \
                 `kepler build` again",
                block.name
            ));
        };
        linked.insert(block.name.clone(), (*script, *hash));
    }
    let scripts: Scripts = Box::new(move || {
        let mut scripts = BTreeMap::new();
        for (block, (script, hash)) in &linked {
            let script = Script::native(*script)
                .map_err(|e| format!("the code of the block `{block}`: {e}"))?;
            scripts.insert(block.clone(), (script, *hash));
        }
        Ok(scripts)
    });
    shown(folder, project, scripts, seed)
}

/// The project in `folder`.
fn loaded(folder: &Path) -> Result<Project, String> {
    loaded_in(&Disk, folder)
}

/// The scripts of the blocks of `project`, from their code: a wasm file, or a script crate that is
/// cooked here.
fn wasm_scripts(folder: &Path, project: &Project, var: &Var<'_>) -> Result<Scripts, String> {
    let mut code = BTreeMap::new();
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some(file) = &block.code else {
            return Err(format!(
                "the block `{}` has systems but no code",
                block.name
            ));
        };
        let file = folder.join(file);
        let bytes = if file.file_name().is_some_and(|name| name == "Cargo.toml") {
            cooked(&file, &cook_folder(folder, var)?, &block.name)?
        } else {
            std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?
        };
        let hash = xxhash_rust::xxh3::xxh3_64(&bytes);
        code.insert(block.name.clone(), (bytes, hash));
    }
    Ok(scripts_of(code))
}

/// The project with `scripts`, ready to show from `seed`, and its screens.
fn shown(
    folder: &Path,
    project: Project,
    scripts: Scripts,
    seed: u64,
) -> Result<(ProjectShow, Vec<Screen>, Table), String> {
    shown_in(&Disk, folder, project, scripts, seed)
}

/// The module of the script crate of `manifest`, cooked in `folder`. Cargo's build folder there
/// makes a cook of an unchanged crate quick.
pub(super) fn cooked(manifest: &Path, folder: &Path, block: &str) -> Result<Vec<u8>, String> {
    let failed = |e: &dyn std::fmt::Display| format!("the block `{block}` doesn't cook: {e}");
    let cook = kepler_cook::Cook::new(
        folder.join("build"),
        kepler_cook::Store::new(folder.join("store")),
    );
    let done = cook.cook(manifest).map_err(|e| failed(&e))?;
    std::fs::read(&done.path).map_err(|e| failed(&e))
}

/// The folder where `kepler play` cooks the project in `project`, so that both share a cook: in
/// `KEPLER_CACHE`, else in the user's cache folder, named by the hash of the project's full path.
/// Never a folder that the project brings, as a cook empties part of it, and never a relative one.
pub(super) fn cook_folder(project: &Path, var: &Var<'_>) -> Result<PathBuf, String> {
    let var = |name| {
        var(name)
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .filter(|folder| folder.is_absolute())
    };
    let user = if cfg!(windows) {
        var("LOCALAPPDATA")
    } else {
        var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|home| home.join(".cache")))
    };
    let cache = var(CACHE)
        .or_else(|| user.map(|folder| folder.join("kepler")))
        .ok_or_else(|| format!("no cache folder to cook in: set `{CACHE}` to an absolute path"))?;
    let project =
        std::fs::canonicalize(project).map_err(|e| format!("{}: {e}", project.display()))?;
    let name = xxhash_rust::xxh3::xxh3_64(project.as_os_str().as_encoded_bytes());
    Ok(cache.join("cooked").join(format!("{name:016x}")))
}
