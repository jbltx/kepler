//! `kepler build`: a native player for a project, with the code of its blocks linked to the engine
//! (decision 0012), like an export. The generated crate only lists the project's blocks: the engine
//! holds no game.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use lexopt::{Arg, Parser};

use crate::play::{DONE, FAILED, Failure, exit, wrong};

const USAGE: &str = "usage: kepler build <project folder> [--out <folder>] [--no-compile]

  Makes a native player for the project: a crate that links the engine's player and the script
  crate of each block with systems, with a copy of the project's data. The player plays the
  project as `kepler play` does in the wasm sandbox, with the same state hashes, but runs the
  blocks' systems as native code. Use `kepler play` while you edit, and this to ship.

  --out <folder>   where the crate and the player go, by default build/<project name>
  --no-compile     writes the crate and copies the data, but doesn't run cargo

Exit codes:
  0  built
  1  the project can't be built
  2  wrong arguments";

/// The folder of the project's data, beside the player. `kepler-player` looks there.
const DATA: &str = "project";
/// The start of the name of the folder where the new data waits until the new player is built:
/// an earlier player and its data stay together until both can be replaced. Each build makes a
/// new one, so no folder of someone else is ever filled or removed.
const STAGED: &str = ".stage";
/// The file name of the installed player, so that a rebuild finds it after the project's name
/// changed. A crate name holds no `.`, so no player takes this name.
const PLAYER: &str = "player.txt";

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(build), "build")
}

#[derive(Debug, Default)]
struct Options {
    help: bool,
    project: Option<PathBuf>,
    out: Option<PathBuf>,
    no_compile: bool,
    /// The cargo to run, else `$CARGO` or `cargo`. Tests set it; no flag does.
    cargo: Option<PathBuf>,
}

fn parse(args: &mut Parser) -> Result<Options, Failure> {
    let mut options = Options::default();
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => {
                // Help only: nothing else on the line may start a build.
                options.help = true;
                return Ok(options);
            }
            Arg::Long("out") => options.out = Some(args.value()?.into()),
            Arg::Long("no-compile") => options.no_compile = true,
            Arg::Value(value) if options.project.is_none() => options.project = Some(value.into()),
            other => return Err(other.unexpected().into()),
        }
    }
    if !options.help && options.project.is_none() {
        return Err(wrong("name the folder of the project"));
    }
    Ok(options)
}

fn build(options: Options) -> Result<u8, Failure> {
    let Some(folder) = options.project.filter(|_| !options.help) else {
        println!("{USAGE}");
        return Ok(DONE);
    };
    let failed = |why: String| Failure(FAILED, why);
    let project = kepler_project::load(&folder).map_err(|problems| {
        let lines: Vec<String> = problems.iter().map(ToString::to_string).collect();
        failed(format!("{}: {}", folder.display(), lines.join("\n")))
    })?;
    let name = crate_name(&project.name);
    let out = options
        .out
        .unwrap_or_else(|| Path::new("build").join(&name));
    // The folder the writes land in: `a/missing/..` is `a`, once `missing` exists.
    let out = resolved(&out).map_err(failed)?;
    let blocks = linked(&folder, &project).map_err(failed)?;
    writable(&folder, &out).map_err(failed)?;
    write_crate(&out, &name, &blocks).map_err(failed)?;
    let staged = fresh_folder(&out, STAGED).map_err(failed)?;
    if let Err(why) = copy_data(&folder, &staged, &out) {
        let _ = std::fs::remove_dir_all(&staged);
        return Err(failed(why));
    }
    let built = if options.no_compile {
        None
    } else {
        let cargo = options.cargo.unwrap_or_else(|| {
            std::env::var_os("CARGO")
                .unwrap_or_else(|| "cargo".into())
                .into()
        });
        match compile(&cargo, &out, &name) {
            Ok(built) => Some(built),
            Err(why) => {
                // The earlier player and its data are left as they were.
                let _ = std::fs::remove_dir_all(&staged);
                return Err(failed(why));
            }
        }
    };
    match install(&out, &name, built.as_deref(), &staged).map_err(failed)? {
        Some(player) => println!("built {}", player.display()),
        None => println!("wrote {}", out.display()),
    }
    Ok(DONE)
}

/// Puts the staged data in place, with the player cargo `built`. Without one, an earlier player
/// goes: it was linked for the data it replaced, and would run its old systems on the new. Only
/// the player that the record names is an earlier player: another file at the new player's path
/// stops the build. The earlier player, data and record are moved aside, not removed, until the
/// new ones are in place, so a failed step puts them back as they were.
/// `staged` is a folder that this build made, and is gone afterwards.
fn install(
    out: &Path,
    name: &str,
    built: Option<&Path>,
    staged: &Path,
) -> Result<Option<PathBuf>, String> {
    install_with(out, name, built, staged, &mut |from, to| {
        std::fs::rename(from, to)
    })
}

/// [`install`], which moves files with `rename`: tests make a move fail.
fn install_with(
    out: &Path,
    name: &str,
    built: Option<&Path>,
    staged: &Path,
    rename: &mut dyn FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Option<PathBuf>, String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let player = out.join(&file);
    let record = out.join(PLAYER);
    let give_up = |why: String| {
        let _ = std::fs::remove_dir_all(staged);
        Err(why)
    };
    // Checked before too, but the folder may have changed since. The earlier player may have
    // had another name: the project's name changed since.
    let earlier = match recorded_player(out) {
        Ok(earlier) => earlier,
        Err(why) => return give_up(why),
    };
    if built.is_some() && earlier.as_ref() != Some(&player) && player.symlink_metadata().is_ok() {
        return give_up(format!(
            "{}: no earlier build made it, so the player can't take its place; move it away",
            player.display()
        ));
    }
    // The new player and the earlier export wait in a folder that this run made, so that no
    // file of someone else beside the export is ever replaced or removed.
    let work = match fresh_folder(out, ".install") {
        Ok(work) => work,
        Err(why) => return give_up(why),
    };
    let staged_player = work.join(&file);
    if let Some(built) = built
        && let Err(e) = std::fs::copy(built, &staged_player)
    {
        let _ = std::fs::remove_dir_all(&work);
        return give_up(failed(built, e));
    }
    let data = out.join(DATA);
    // Each rename done, to undo in reverse order.
    let mut moved: Vec<(PathBuf, PathBuf)> = vec![];
    // Whether a new record was begun: only then is the one at its path not the earlier one.
    let mut recorded = false;
    let mut steps = || -> Result<(), String> {
        let mut step = |from: &Path, to: &Path| -> Result<(), String> {
            rename(from, to).map_err(|e| failed(from, e))?;
            moved.push((from.to_owned(), to.to_owned()));
            Ok(())
        };
        for (n, old) in earlier.iter().chain([&record, &data]).enumerate() {
            if old.symlink_metadata().is_ok() {
                // Numbered: the earlier player may be named like the data.
                step(old, &work.join(format!("old.{n}")))?;
            }
        }
        step(staged, &data)?;
        if built.is_some() {
            step(&staged_player, &player)?;
            recorded = true;
            std::fs::write(&record, &file).map_err(|e| failed(&record, e))?;
        }
        Ok(())
    };
    let result = steps();
    if let Err(why) = result {
        if recorded {
            // Cut short, maybe: the earlier record is still aside.
            let _ = std::fs::remove_file(&record);
        }
        for (from, to) in moved.iter().rev() {
            let _ = rename(to, from);
        }
        let _ = std::fs::remove_file(&staged_player);
        // Empty unless a part of the earlier export couldn't be put back: then it stays there.
        let _ = std::fs::remove_dir(&work);
        return give_up(why);
    }
    // All that is left in it is the earlier export, which this run replaced.
    let _ = std::fs::remove_dir_all(&work);
    Ok(built.map(|_| player))
}

/// A new, empty folder in `out` whose name starts with `start`, made by this call: a folder of
/// that name that was there before is never taken. Its name starts with `.` and so is never a
/// player's, and the data copy skips it.
fn fresh_folder(out: &Path, start: &str) -> Result<PathBuf, String> {
    for n in 0..1000 {
        let folder = out.join(format!("{start}.{n}"));
        match std::fs::create_dir(&folder) {
            Ok(()) => return Ok(folder),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", folder.display())),
        }
    }
    Err(format!(
        "{}: no free name for a folder of its own; remove the `{start}.*` folders",
        out.display()
    ))
}

/// Whether `file`, read from the record of an earlier build, names a player beside it: a crate
/// name, never a path or one of the crate's own files.
fn player_file(file: &str) -> bool {
    let name = file
        .strip_suffix(std::env::consts::EXE_SUFFIX)
        .unwrap_or(file);
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && ![DATA, "src", "target"].contains(&name)
}

/// A block whose systems the player links: its name in the project, and its script crate.
#[derive(Debug, PartialEq)]
struct Linked {
    block: String,
    /// The crate's package name.
    package: String,
    /// Its folder, absolute.
    path: PathBuf,
    /// Its name in the generated crate, a Rust name unlike any package name: unique per folder.
    alias: String,
}

/// The script crate of each block of `project` with systems, in the project's order.
fn linked(folder: &Path, project: &kepler_project::Project) -> Result<Vec<Linked>, String> {
    let mut blocks = vec![];
    for block in project.blocks.iter().filter(|b| !b.systems.is_empty()) {
        let Some(code) = &block.code else {
            return Err(format!(
                "the block `{}` has systems but no code",
                block.name
            ));
        };
        if code.file_name().is_none_or(|file| file != "Cargo.toml") {
            return Err(format!(
                "the block `{}` brings its systems as `{}`: a native build needs their script \
                 crate, its Cargo.toml",
                block.name,
                code.display()
            ));
        }
        let manifest = folder.join(code);
        let text = std::fs::read_to_string(&manifest)
            .map_err(|e| format!("{}: {e}", manifest.display()))?;
        let package = package_name(&text)
            .ok_or_else(|| format!("{}: no [package] name", manifest.display()))?;
        let path = std::fs::canonicalize(manifest.parent().unwrap_or(Path::new(".")))
            .map_err(|e| format!("{}: {e}", manifest.display()))?;
        let next = Linked::new(&block.name, package, path, &blocks);
        blocks.push(next);
    }
    Ok(blocks)
}

impl Linked {
    /// The block `block` with the script crate `package` in `path`, after `blocks`: the same
    /// alias as a block of `blocks` with that crate, else a new one.
    fn new(block: &str, package: String, path: PathBuf, blocks: &[Linked]) -> Self {
        let alias = blocks
            .iter()
            .find(|b| b.path == path)
            .map_or_else(|| alias(&package, blocks), |b| b.alias.clone());
        Linked {
            block: block.to_owned(),
            package,
            path,
            alias,
        }
    }
}

/// A dependency name for `package` that no crate of `blocks` has. It is a Rust name and never a
/// package name, so cargo calls the crate by it: not by a `[lib] name`, and never by a keyword.
fn alias(package: &str, blocks: &[Linked]) -> String {
    let base: String = package
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let base = format!("block_{base}");
    let mut name = base.clone();
    let mut n = 1;
    while blocks.iter().any(|b| b.alias == name) {
        n += 1;
        name = format!("{base}_{n}");
    }
    name
}

/// The name of the package in the Cargo.toml `text`.
fn package_name(text: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let name = table.get("package")?.get("name")?.as_str()?;
    Some(name.to_owned())
}

/// A name that cargo takes for a package and a program, from the project's name.
fn crate_name(project: &str) -> String {
    let name: String = project
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect();
    let name = name.trim_matches('-');
    // The player goes beside the crate's own files and folders, so it can't take their names.
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("project-{name}")
    } else if [DATA, "src", "target", "test"].contains(&name) {
        format!("{name}-player")
    } else {
        name.to_owned()
    }
}

/// The folder of this engine, which the generated crate links.
fn engine() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::canonicalize(&root).map_err(|e| format!("the engine at {}: {e}", root.display()))
}

/// The first line of a crate that `kepler build` wrote.
const MADE: &str = "# Made by `kepler build`.";

/// Checks, before anything is written, that a build in `out` neither replaces nor deletes what it
/// didn't make: `out` is new, empty or an earlier build, and its data folder doesn't hold the
/// project in `folder`.
fn writable(folder: &Path, out: &Path) -> Result<(), String> {
    let source = std::fs::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let out_real = resolved(out)?;
    if source.starts_with(out_real.join(DATA)) {
        return Err(format!(
            "{}: the build would replace the project itself; choose another --out",
            out.display()
        ));
    }
    let Ok(mut entries) = std::fs::read_dir(out) else {
        return if out.exists() {
            Err(format!("{}: not a folder", out.display()))
        } else {
            Ok(())
        };
    };
    if entries.next().is_none() {
        return Ok(());
    }
    let made = std::fs::read_to_string(out.join("Cargo.toml")).is_ok_and(|t| t.starts_with(MADE));
    if made {
        recorded_player(out).map(|_| ())
    } else {
        Err(format!(
            "{}: holds files that `kepler build` didn't write; choose an empty or new --out",
            out.display()
        ))
    }
}

/// The earlier player that the record at `out` names, if there is a record and that player is
/// still there. A record that isn't a plain file, can't be read or names no player, or a player
/// that isn't a plain file, is someone else's: a rebuild would move it aside and remove it, or
/// leave an earlier player beside new data, so the build stops instead.
fn recorded_player(out: &Path) -> Result<Option<PathBuf>, String> {
    let record = out.join(PLAYER);
    let theirs = |what: &str| Err(format!("{}: {what}; move it away", record.display()));
    match record.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", record.display())),
        Ok(meta) if !meta.is_file() => return theirs("not a file that `kepler build` wrote"),
        Ok(_) => {}
    }
    let Ok(file) = std::fs::read_to_string(&record) else {
        return theirs("can't be read as a file that `kepler build` wrote");
    };
    if !player_file(&file) {
        return theirs("names no player, so `kepler build` didn't write it");
    }
    let player = out.join(&file);
    match player.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{}: {e}", player.display())),
        Ok(meta) if !meta.is_file() => Err(format!(
            "{}: the record names it, but it isn't a player that `kepler build` wrote; move it \
             away",
            player.display()
        )),
        Ok(_) => Ok(Some(player)),
    }
}

/// `path` without links, `.` or `..`, also when its last parts don't exist yet.
fn resolved(path: &Path) -> Result<PathBuf, String> {
    let absolute = std::path::absolute(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut real = PathBuf::new();
    for part in absolute.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                real.pop();
            }
            part => {
                real.push(part);
                // Resolves a link before a later `..` leaves it.
                if let Ok(found) = std::fs::canonicalize(&real) {
                    real = found;
                }
            }
        }
    }
    Ok(real)
}

/// A path in a TOML string.
fn quoted(path: &Path) -> String {
    format!("{:?}", path.to_string_lossy())
}

/// The Cargo.toml of the generated crate.
fn manifest(name: &str, engine: &Path, blocks: &[Linked]) -> String {
    let mut text = format!(
        "{MADE} It links the engine's player and the systems of the project's blocks:\n# run `kepler build` again rather than change it.\n\n\
         [package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nkepler-player = {{ path = {} }}\n",
        quoted(&engine.join("apps/player"))
    );
    let mut listed: Vec<&str> = vec![];
    for block in blocks {
        if listed.contains(&block.alias.as_str()) {
            continue;
        }
        listed.push(&block.alias);
        let _ = writeln!(
            text,
            "{} = {{ package = {:?}, path = {} }}",
            block.alias,
            block.package,
            quoted(&block.path)
        );
    }
    // Its own workspace, even in a folder of the engine's.
    text.push_str("\n[workspace]\n");
    text
}

/// The main.rs of the generated crate: it hands each block's systems to the player, by name.
fn main_rs(blocks: &[Linked]) -> String {
    let mut text = String::from(
        "//! Made by `kepler build`: the player of a project, with its blocks' systems linked in.\n\n\
         const NATIVES: kepler_player::Natives = &[\n",
    );
    for block in blocks {
        let _ = writeln!(text, "    ({:?}, {}::SCRIPT),", block.block, block.alias);
    }
    text.push_str(
        "];\n\nfn main() -> std::process::ExitCode {\n    kepler_player::run_native(NATIVES)\n}\n",
    );
    text
}

fn write_crate(out: &Path, name: &str, blocks: &[Linked]) -> Result<(), String> {
    let engine = engine()?;
    std::fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    write_in(
        out,
        "Cargo.toml",
        manifest(name, &engine, blocks).as_bytes(),
    )?;
    write_in(out, "src/main.rs", main_rs(blocks).as_bytes())?;
    // The engine's versions of its dependencies, which its gates checked. One that is there,
    // even a link, is cargo's or the user's: it stays.
    if out.join("Cargo.lock").symlink_metadata().is_err() {
        let lock = engine.join("Cargo.lock");
        let text = std::fs::read(&lock).map_err(|e| format!("{}: {e}", lock.display()))?;
        write_in(out, "Cargo.lock", &text)?;
    }
    Ok(())
}

/// Writes `text` to the file `relative` in `out` without following a link: each folder on the
/// way must be a real folder, and a link at the file is replaced, not written through. The text
/// goes to a new file beside it first, which then takes the file's place.
fn write_in(out: &Path, relative: &str, text: &[u8]) -> Result<(), String> {
    use std::io::Write as _;
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let mut folder = out.to_owned();
    let parts: Vec<&str> = relative.split('/').collect();
    let Some((file, folders)) = parts.split_last() else {
        return Err(format!("{}: no file name", out.display()));
    };
    for part in folders {
        folder.push(part);
        match folder.symlink_metadata() {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(format!(
                    "{}: not a folder that `kepler build` made; move it away",
                    folder.display()
                ));
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&folder).map_err(|e| failed(&folder, e))?;
            }
            Err(e) => return Err(failed(&folder, e)),
        }
    }
    let path = folder.join(file);
    for n in 0..1000 {
        let new = folder.join(format!(".{file}.new.{n}"));
        // `create_new` never opens through a link: a link at that name is a name taken.
        let mut opened = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&new)
        {
            Ok(opened) => opened,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(failed(&new, e)),
        };
        let written = opened
            .write_all(text)
            .and_then(|()| std::fs::rename(&new, &path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&new);
            return Err(failed(&path, e));
        }
        return Ok(());
    }
    Err(format!(
        "{}: no free name for a new file beside it",
        path.display()
    ))
}

/// Copies the project in `from` to `to`, without build folders, hidden files and `skip`.
fn copy_data(from: &Path, to: &Path, skip: &Path) -> Result<(), String> {
    let skip = std::fs::canonicalize(skip).map_err(|e| format!("{}: {e}", skip.display()))?;
    let root = std::fs::canonicalize(from).map_err(|e| format!("{}: {e}", from.display()))?;
    copy_all(&root, to, &skip, &root, &mut vec![root.clone()])
}

/// Copies `from` to `to`. A link is copied as what it names, which must be in `root`: the
/// export ships the project, never a file beside it. `copying` holds the real folders being
/// copied, `from` last: a link back to one of them is a loop, even through sibling folders.
fn copy_all(
    from: &Path,
    to: &Path,
    skip: &Path,
    root: &Path,
    copying: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    std::fs::create_dir_all(to).map_err(|e| failed(to, e))?;
    let mut entries: Vec<_> = std::fs::read_dir(from)
        .map_err(|e| failed(from, e))?
        .collect::<Result<_, _>>()
        .map_err(|e| failed(from, e))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let path = entry.path();
        if name.to_string_lossy().starts_with('.') || name == "target" {
            continue;
        }
        let kind = entry.file_type().map_err(|e| failed(&path, e))?;
        let real = if kind.is_symlink() {
            let real = std::fs::canonicalize(&path).map_err(|e| failed(&path, e))?;
            if !real.starts_with(root) {
                return Err(format!(
                    "{}: links to {}, outside the project",
                    path.display(),
                    real.display()
                ));
            }
            real
        } else {
            path.clone()
        };
        if real.is_dir() {
            if std::fs::canonicalize(&real).is_ok_and(|p| p == skip) {
                continue;
            }
            if kind.is_symlink() && (from.starts_with(&real) || copying.contains(&real)) {
                return Err(format!(
                    "{}: links to a folder that holds it, a loop",
                    path.display()
                ));
            }
            copying.push(real.clone());
            copy_all(&real, &to.join(&name), skip, root, copying)?;
            copying.pop();
        } else {
            std::fs::copy(&real, to.join(&name)).map_err(|e| failed(&path, e))?;
        }
    }
    Ok(())
}

/// Compiles the crate in `out` for release: where cargo put the player.
fn compile(cargo: &Path, out: &Path, name: &str) -> Result<PathBuf, String> {
    let run = Command::new(cargo)
        .args([
            "build",
            "--release",
            "--message-format=json-render-diagnostics",
            "--manifest-path",
        ])
        .arg(out.join("Cargo.toml"))
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if !run.status.success() {
        return Err(format!("cargo couldn't build {}", out.display()));
    }
    executable(&String::from_utf8_lossy(&run.stdout), name).ok_or_else(|| {
        format!(
            "cargo built {} but named no program `{name}`",
            out.display()
        )
    })
}

/// The program `name` in cargo's JSON messages: where it is, whatever target folder and target
/// cargo's settings chose.
fn executable(messages: &str, name: &str) -> Option<PathBuf> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == name)
        .filter_map(|m| m["executable"].as_str().map(PathBuf::from))
        .next_back()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn engine_path(path: &str) -> PathBuf {
        engine().unwrap().join(path)
    }

    fn loaded(folder: &Path) -> kepler_project::Project {
        kepler_project::load(folder).unwrap_or_else(|problems| panic!("{problems:#?}"))
    }

    /// The neutral project of the runtime's tests, in a folder of its own, whose block names its
    /// script crate as its code instead of a wasm file.
    fn neutral(name: &str) -> PathBuf {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let project = scratch.join("game");
        copy_data(&engine_path(RUNTIME), &project, &scratch).unwrap();
        let manifest = project.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replace("blocks/drift/drift.wasm", &format!("{DRIFT}/Cargo.toml"));
        std::fs::write(&manifest, text).unwrap();
        project
    }

    const RUNTIME: &str = "crates/sim/runtime/tests/project";
    /// The drift block's script crate, in the project.
    const DRIFT: &str = "blocks/drift/systems/drift";

    /// The crate lists the project's one block, and nothing of the game.
    #[test]
    fn the_crate_links_the_player_and_each_block() {
        let folder = neutral("links");
        let blocks = linked(&folder, &loaded(&folder)).unwrap();
        assert_eq!(
            blocks,
            [Linked {
                block: "drift".into(),
                package: "kepler-runtime-test-drift".into(),
                path: std::fs::canonicalize(folder.join(DRIFT)).unwrap(),
                alias: "block_kepler_runtime_test_drift".into(),
            }]
        );
        let main = main_rs(&blocks);
        assert!(
            main.contains("(\"drift\", block_kepler_runtime_test_drift::SCRIPT),"),
            "{main}"
        );
        assert!(
            main.contains("kepler_player::run_native(NATIVES)"),
            "{main}"
        );
        let manifest = manifest("drift-field", &engine().unwrap(), &blocks);
        let table: toml::Table = toml::from_str(&manifest).unwrap();
        let dependencies = table["dependencies"].as_table().unwrap();
        let keys: Vec<&str> = dependencies.keys().map(String::as_str).collect();
        assert_eq!(keys, ["kepler-player", "block_kepler_runtime_test_drift"]);
        assert!(table.contains_key("workspace"), "{manifest}");
    }

    /// A native build needs the script crate: a block that brings only a wasm file can't link.
    #[test]
    fn a_block_with_only_wasm_can_not_link() {
        let folder = engine_path(RUNTIME);
        let said = linked(&folder, &loaded(&folder)).unwrap_err();
        assert!(
            said.starts_with("the block `drift` brings its systems as"),
            "{said}"
        );
    }

    #[test]
    fn a_project_name_becomes_a_crate_name() {
        assert_eq!(crate_name("playground"), "playground");
        assert_eq!(crate_name("Drift Field"), "drift-field");
        assert_eq!(crate_name("3d"), "project-3d");
        assert_eq!(crate_name("!!"), "project-");
        // Beside the player are the data folder and the crate's own folders.
        assert_eq!(crate_name("Project"), "project-player");
        assert_eq!(crate_name("src"), "src-player");
        assert_eq!(crate_name("target"), "target-player");
    }

    /// Two blocks may share a script crate, and two crates may differ only by `-` and `_`. Each
    /// crate is renamed, so cargo calls it by its alias, not by a `[lib] name` or a keyword.
    #[test]
    fn each_script_crate_is_listed_once_by_a_name_of_its_own() {
        let mut blocks = vec![];
        for (block, package, path) in [
            ("a", "moves", "/x/moves"),
            ("b", "moves", "/x/moves"),
            ("c", "more-moves", "/x/more"),
            ("d", "more_moves", "/y/more"),
            ("e", "kepler-player", "/y/player"),
            ("f", "type", "/y/type"),
            ("g", "block_moves", "/y/block"),
        ] {
            let linked = Linked::new(block, package.into(), path.into(), &blocks);
            blocks.push(linked);
        }
        let manifest = manifest("game", Path::new("/engine"), &blocks);
        let table: toml::Table =
            toml::from_str(&manifest).unwrap_or_else(|e| panic!("{e}\n{manifest}"));
        let dependencies = table["dependencies"].as_table().unwrap();
        let keys: Vec<&str> = dependencies.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            [
                "kepler-player",
                "block_moves",
                "block_more_moves",
                "block_more_moves_2",
                "block_kepler_player",
                "block_type",
                "block_block_moves",
            ]
        );
        for (key, dependency) in dependencies.iter().skip(1) {
            let package = dependency["package"].as_str().unwrap();
            assert_ne!(key, package, "{manifest}");
        }
        assert_eq!(
            dependencies["block_more_moves_2"]["package"].as_str(),
            Some("more_moves")
        );
        let main = main_rs(&blocks);
        for line in [
            "(\"a\", block_moves::SCRIPT),",
            "(\"b\", block_moves::SCRIPT),",
            "(\"c\", block_more_moves::SCRIPT),",
            "(\"d\", block_more_moves_2::SCRIPT),",
            "(\"e\", block_kepler_player::SCRIPT),",
            "(\"f\", block_type::SCRIPT),",
            "(\"g\", block_block_moves::SCRIPT),",
        ] {
            assert!(main.contains(line), "{line}\n{main}");
        }
    }

    /// The player is where cargo says it built it, not where its target folder usually is.
    #[test]
    fn the_player_is_where_cargo_put_it() {
        let messages = [
            r#"{"reason":"compiler-artifact","target":{"name":"moves"},"executable":null}"#,
            "not json",
            r#"{"reason":"compiler-artifact","target":{"name":"game"},"executable":"/t/x86_64/release/game"}"#,
            r#"{"reason":"build-finished","success":true}"#,
        ]
        .join("\n");
        assert_eq!(
            executable(&messages, "game"),
            Some(PathBuf::from("/t/x86_64/release/game"))
        );
        assert_eq!(executable(&messages, "moves"), None);
    }

    /// Whether a folder of staged data is left in `out`.
    fn staged_in(out: &Path) -> bool {
        std::fs::read_dir(out)
            .unwrap()
            .flatten()
            .any(|e| e.file_name().to_string_lossy().starts_with(STAGED))
    }

    /// A stand-in for cargo in `folder`: a shell script that runs `body`.
    #[cfg(unix)]
    fn fake_cargo(folder: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = folder.join("cargo");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The player is copied from where cargo said, beside the data; a failed or silent cargo is
    /// said.
    #[cfg(unix)]
    #[test]
    fn the_player_is_copied_from_what_cargo_built() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-compile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let out = scratch.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let built = scratch.join("elsewhere/game");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "the player").unwrap();

        let cargo = fake_cargo(
            &scratch,
            &format!(
                r#"echo '{{"reason":"compiler-artifact","target":{{"name":"game"}},"executable":"{}"}}'"#,
                built.display()
            ),
        );
        assert_eq!(compile(&cargo, &out, "game").unwrap(), built);
        let staged = fresh_folder(&out, STAGED).unwrap();
        let player = install(&out, "game", Some(&built), &staged)
            .unwrap()
            .unwrap();
        assert_eq!(player, out.join("game"));
        assert_eq!(std::fs::read_to_string(&player).unwrap(), "the player");
        assert!(out.join(DATA).is_dir());
        assert!(!staged_in(&out));

        let said = compile(&fake_cargo(&scratch, "true"), &out, "game").unwrap_err();
        assert!(said.contains("named no program `game`"), "{said}");
        let said = compile(&fake_cargo(&scratch, "exit 101"), &out, "game").unwrap_err();
        assert!(said.starts_with("cargo couldn't build"), "{said}");
        let said = compile(&scratch.join("no-cargo"), &out, "game").unwrap_err();
        assert!(said.starts_with("can't run cargo"), "{said}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A rebuild that cargo fails leaves the earlier player beside its own data; a rebuild
    /// without cargo takes the earlier player away, since it was linked for other data.
    #[cfg(unix)]
    #[test]
    fn a_player_never_runs_beside_data_of_another_build() {
        let project = neutral("rebuild");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let name = crate_name(&loaded(&project).name);
        let player = out.join(&name);
        std::fs::write(&player, "the old player").unwrap();
        std::fs::write(out.join(PLAYER), &name).unwrap();
        std::fs::write(out.join(DATA).join("old"), "").unwrap();
        std::fs::write(project.join("new"), "").unwrap();

        let Err(Failure(code, said)) = build(Options {
            project: Some(project.clone()),
            out: Some(out.clone()),
            cargo: Some(fake_cargo(&scratch, "exit 101")),
            ..Options::default()
        }) else {
            panic!("a failed cargo built");
        };
        assert_eq!(code, FAILED);
        assert!(said.starts_with("cargo couldn't build"), "{said}");
        assert_eq!(std::fs::read_to_string(&player).unwrap(), "the old player");
        assert!(out.join(DATA).join("old").exists());
        assert!(!out.join(DATA).join("new").exists());
        assert!(!staged_in(&out));

        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!player.exists());
        assert!(out.join(DATA).join("new").exists());
        assert!(!out.join(DATA).join("old").exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A link is copied as what it names inside the project; a link out of it stops the build,
    /// whether it names a file or a folder, and so does a link to a folder that holds it.
    #[cfg(unix)]
    #[test]
    fn links_never_bring_files_from_outside_the_project() {
        use std::os::unix::fs::symlink;
        let project = neutral("links-out");
        let scratch = project.parent().unwrap().to_owned();
        let secret = scratch.join("secret");
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(secret.join("key"), "private").unwrap();
        symlink(project.join("project.toml"), project.join("inside.toml")).unwrap();
        symlink(project.join("blocks"), project.join("more")).unwrap();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let data = out.join(DATA);
        assert!(data.join("inside.toml").is_file());
        assert!(data.join("more/drift/block.toml").is_file());

        for (link, target) in [
            ("key", secret.join("key")),
            ("secrets", secret.clone()),
            ("loop", project.join("blocks")),
        ] {
            let at = if link == "loop" {
                project.join("blocks/drift/loop")
            } else {
                project.join(link)
            };
            symlink(&target, &at).unwrap();
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("copied the link {link}");
            };
            assert_eq!(code, FAILED);
            assert!(
                said.contains("outside the project") || said.contains("holds it"),
                "{said}"
            );
            std::fs::remove_file(&at).unwrap();
        }
        let copied = std::fs::read_dir(&data).unwrap();
        assert!(
            copied
                .flatten()
                .all(|e| e.file_name() != "key" && e.file_name() != "secrets")
        );
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A fake cargo in `scratch` that says it built the program `name` from `built`.
    #[cfg(unix)]
    fn cargo_for(scratch: &Path, name: &str, built: &Path) -> PathBuf {
        fake_cargo(
            scratch,
            &format!(
                r#"echo '{{"reason":"compiler-artifact","target":{{"name":"{name}"}},"executable":"{}"}}'"#,
                built.display()
            ),
        )
    }

    /// The player of an earlier build goes also when the project took another name since, with
    /// or without a new player.
    #[cfg(unix)]
    #[test]
    fn a_renamed_project_takes_its_earlier_player_away() {
        let project = neutral("renamed");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let built = scratch.join("elsewhere/player");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "a player").unwrap();
        let compiled = |name: &str| {
            build(Options {
                project: Some(project.clone()),
                out: Some(out.clone()),
                cargo: Some(cargo_for(&scratch, name, &built)),
                ..Options::default()
            })
            .ok()
        };
        let rename = |from: &str, to: &str| {
            let manifest = project.join("project.toml");
            let text = std::fs::read_to_string(&manifest).unwrap();
            let text = text.replace(&format!("name = \"{from}\""), &format!("name = \"{to}\""));
            std::fs::write(&manifest, text).unwrap();
        };
        assert_eq!(compiled("drift-field"), Some(DONE));
        assert!(out.join("drift-field").is_file());

        rename("drift-field", "Alpha");
        assert_eq!(compiled("alpha"), Some(DONE));
        assert!(!out.join("drift-field").exists());
        assert!(out.join("alpha").is_file());

        rename("Alpha", "Beta");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!out.join("alpha").exists());
        assert!(!out.join("beta").exists());
        assert!(!out.join(PLAYER).exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A player that can't be copied leaves the earlier player beside its own data.
    #[test]
    fn a_failed_copy_keeps_the_earlier_player() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let out = scratch.join("out");
        std::fs::create_dir_all(out.join(DATA)).unwrap();
        std::fs::write(out.join(DATA).join("old"), "").unwrap();
        let player = out.join(format!("game{}", std::env::consts::EXE_SUFFIX));
        std::fs::write(&player, "the old player").unwrap();
        std::fs::write(
            out.join(PLAYER),
            player.file_name().unwrap().as_encoded_bytes(),
        )
        .unwrap();
        let staged = fresh_folder(&out, STAGED).unwrap();

        let said = install(&out, "game", Some(&scratch.join("missing")), &staged).unwrap_err();
        assert!(said.contains("missing"), "{said}");
        assert_eq!(std::fs::read_to_string(&player).unwrap(), "the old player");
        assert!(out.join(DATA).join("old").exists());
        assert!(!staged_in(&out));
        let names: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names.len(), 3, "{names:?}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A step that fails after the earlier export was moved aside puts it back: the player, its
    /// data and the record.
    #[test]
    fn a_failed_install_puts_the_earlier_export_back() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-undo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let out = scratch.join("out");
        std::fs::create_dir_all(out.join(DATA)).unwrap();
        std::fs::write(out.join(DATA).join("old"), "").unwrap();
        let file = format!("alpha{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(out.join(&file), "the old player").unwrap();
        std::fs::write(out.join(PLAYER), &file).unwrap();
        let built = scratch.join("built");
        std::fs::write(&built, "the new player").unwrap();

        // No staged data: moving it in fails once the earlier export is aside.
        let said = install(&out, "beta", Some(&built), &out.join(".stage.9")).unwrap_err();
        assert!(said.contains(".stage.9"), "{said}");
        let read = |path: &str| std::fs::read_to_string(out.join(path)).unwrap();
        assert_eq!(read(&file), "the old player");
        assert_eq!(read(PLAYER), file);
        assert!(out.join(DATA).join("old").exists());
        let mut names: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut expected = vec![file.clone(), DATA.to_owned(), PLAYER.to_owned()];
        expected.sort();
        assert_eq!(names, expected);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// Only the player that the record names goes: a file of someone else at the new player's
    /// path is left as it is, and a new player doesn't take its place.
    #[cfg(unix)]
    #[test]
    fn only_the_recorded_player_is_replaced() {
        let project = neutral("not-ours");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let built = scratch.join("elsewhere/player");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "a player").unwrap();
        let compiled = |name: &str| {
            build(Options {
                project: Some(project.clone()),
                out: Some(out.clone()),
                cargo: Some(cargo_for(&scratch, name, &built)),
                ..Options::default()
            })
        };
        let rename = |from: &str, to: &str| {
            let manifest = project.join("project.toml");
            let text = std::fs::read_to_string(&manifest).unwrap();
            let text = text.replace(&format!("name = \"{from}\""), &format!("name = \"{to}\""));
            std::fs::write(&manifest, text).unwrap();
        };
        rename("drift-field", "Alpha");
        assert_eq!(compiled("alpha").ok(), Some(DONE));
        std::fs::write(out.join(DATA).join("old"), "").unwrap();
        std::fs::write(out.join("license"), "the terms").unwrap();
        std::fs::create_dir_all(out.join("beta")).unwrap();

        rename("Alpha", "Beta");
        let Err(Failure(code, said)) = compiled("beta") else {
            panic!("a player took the place of a folder");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("no earlier build made it"), "{said}");
        assert!(out.join("alpha").is_file());
        assert!(out.join("beta").is_dir());
        assert!(out.join(DATA).join("old").exists());
        assert!(!staged_in(&out));

        rename("Beta", "License");
        let Err(Failure(_, said)) = compiled("license") else {
            panic!("a player took the place of a file");
        };
        assert!(said.contains("no earlier build made it"), "{said}");
        assert_eq!(
            std::fs::read_to_string(out.join("license")).unwrap(),
            "the terms"
        );
        assert!(out.join("alpha").is_file());

        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert_eq!(
            std::fs::read_to_string(out.join("license")).unwrap(),
            "the terms"
        );
        assert!(!out.join("alpha").exists());
        assert!(!out.join(PLAYER).exists());
        assert!(!out.join(DATA).join("old").exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// Files of someone else beside the export, at names a rebuild once used for its backups
    /// and its staged player, are never removed or written through, a link included.
    #[cfg(unix)]
    #[test]
    fn a_rebuild_keeps_files_it_did_not_make() {
        use std::os::unix::fs::symlink;
        let project = neutral("not-backups");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let built = scratch.join("elsewhere/player");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "a player").unwrap();
        let name = crate_name(&loaded(&project).name);
        let compiled = || {
            build(Options {
                project: Some(project.clone()),
                out: Some(out.clone()),
                cargo: Some(cargo_for(&scratch, &name, &built)),
                ..Options::default()
            })
            .ok()
        };
        assert_eq!(compiled(), Some(DONE));
        let theirs = scratch.join("theirs");
        std::fs::write(&theirs, "outside").unwrap();
        std::fs::create_dir_all(out.join("project.old")).unwrap();
        std::fs::write(out.join("project.old/work"), "kept").unwrap();
        std::fs::write(out.join(format!("{name}.old")), "kept").unwrap();
        std::fs::write(out.join("player.txt.old"), "kept").unwrap();
        symlink(&theirs, out.join(format!("{name}.next"))).unwrap();
        std::fs::create_dir_all(out.join(".install.0")).unwrap();
        std::fs::write(out.join(".install.0/work"), "kept").unwrap();

        assert_eq!(compiled(), Some(DONE));
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "outside");
        for kept in [
            "project.old/work".to_owned(),
            format!("{name}.old"),
            "player.txt.old".to_owned(),
            ".install.0/work".to_owned(),
        ] {
            assert_eq!(
                std::fs::read_to_string(out.join(&kept)).unwrap(),
                "kept",
                "{kept}"
            );
        }
        assert!(out.join(format!("{name}.next")).is_symlink());
        assert_eq!(
            std::fs::read_to_string(out.join(&name)).unwrap(),
            "a player"
        );
        assert!(!out.join(".install.1").exists());

        // A player in the way stops the build, and the staged path of someone else stays.
        std::fs::remove_file(out.join(PLAYER)).unwrap();
        assert_eq!(compiled(), None);
        assert!(out.join(format!("{name}.next")).is_symlink());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A folder of someone else at the name where a build once staged its data stays as it is,
    /// and a rebuild leaves no staged data behind.
    #[test]
    fn a_rebuild_keeps_a_folder_at_the_old_staged_name() {
        let project = neutral("old-stage");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        std::fs::create_dir_all(out.join("project.next")).unwrap();
        std::fs::write(out.join("project.next/work"), "kept").unwrap();
        std::fs::create_dir_all(out.join(".stage.0")).unwrap();
        std::fs::write(out.join(".stage.0/work"), "kept").unwrap();

        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        for kept in ["project.next/work", ".stage.0/work"] {
            assert_eq!(
                std::fs::read_to_string(out.join(kept)).unwrap(),
                "kept",
                "{kept}"
            );
        }
        assert!(!out.join(".stage.1").exists());
        assert!(!out.join(DATA).join("work").exists());
        loaded(&out.join(DATA));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A rebuild replaces a link at a file of the crate instead of writing through it, and stops
    /// at a link where a folder of the crate goes: a file outside the export is never written.
    #[cfg(unix)]
    #[test]
    fn the_crate_is_never_written_through_a_link() {
        use std::os::unix::fs::symlink;
        let project = neutral("write-links");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let theirs = scratch.join("theirs");
        std::fs::create_dir_all(&theirs).unwrap();
        std::fs::write(theirs.join("main.rs"), "outside").unwrap();

        std::fs::remove_file(out.join("src/main.rs")).unwrap();
        symlink(theirs.join("main.rs"), out.join("src/main.rs")).unwrap();
        std::fs::remove_file(out.join("Cargo.lock")).unwrap();
        symlink(theirs.join("lock"), out.join("Cargo.lock")).unwrap();
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert_eq!(
            std::fs::read_to_string(theirs.join("main.rs")).unwrap(),
            "outside"
        );
        assert!(!theirs.join("lock").exists());
        assert!(!out.join("src/main.rs").is_symlink());
        assert!(
            std::fs::read_to_string(out.join("src/main.rs"))
                .unwrap()
                .contains("run_native")
        );

        std::fs::remove_dir_all(out.join("src")).unwrap();
        symlink(&theirs, out.join("src")).unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &out) else {
            panic!("wrote through a linked folder");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("not a folder"), "{said}");
        assert_eq!(
            std::fs::read_to_string(theirs.join("main.rs")).unwrap(),
            "outside"
        );
        let names: Vec<_> = std::fs::read_dir(&theirs).unwrap().flatten().collect();
        assert_eq!(names.len(), 1, "{names:?}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A move that fails before the earlier record was moved aside leaves that record: the
    /// earlier player stays recorded as this build's.
    #[test]
    fn a_failed_first_move_keeps_the_record() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-first-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let out = scratch.join("out");
        std::fs::create_dir_all(out.join(DATA)).unwrap();
        let staged = fresh_folder(&out, STAGED).unwrap();
        let file = format!("alpha{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(out.join(&file), "the old player").unwrap();
        std::fs::write(out.join(PLAYER), &file).unwrap();
        let built = scratch.join("built");
        std::fs::write(&built, "the new player").unwrap();

        let player = out.join(&file);
        let mut locked = |from: &Path, to: &Path| {
            if from == player {
                Err(std::io::Error::other("locked"))
            } else {
                std::fs::rename(from, to)
            }
        };
        let said = install_with(&out, "alpha", Some(&built), &staged, &mut locked).unwrap_err();
        assert!(said.contains("locked"), "{said}");
        let read = |path: &str| std::fs::read_to_string(out.join(path)).unwrap();
        assert_eq!(read(&file), "the old player");
        assert_eq!(read(PLAYER), file);
        assert!(out.join(DATA).is_dir());
        let mut names: Vec<_> = std::fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().into_string().unwrap())
            .collect();
        names.sort();
        let mut expected = vec![file.clone(), DATA.to_owned(), PLAYER.to_owned()];
        expected.sort();
        assert_eq!(names, expected);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A folder at the record's path is someone else's: the build stops, and never moves or
    /// removes it or what it holds.
    #[test]
    fn a_folder_at_the_record_is_kept() {
        let project = neutral("record-folder");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        no_compile(&project, &out).unwrap();
        std::fs::create_dir_all(out.join(PLAYER)).unwrap();
        std::fs::write(out.join(PLAYER).join("mine.txt"), "kept").unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &out) else {
            panic!("rebuilt over a folder at the record");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("not a file"), "{said}");
        let kept = std::fs::read_to_string(out.join(PLAYER).join("mine.txt")).unwrap();
        assert_eq!(kept, "kept");

        // The check in the install too, for a folder made after the first one.
        let staged = fresh_folder(&out, STAGED).unwrap();
        let said = install(&out, "alpha", None, &staged).unwrap_err();
        assert!(said.contains("not a file"), "{said}");
        let kept = std::fs::read_to_string(out.join(PLAYER).join("mine.txt")).unwrap();
        assert_eq!(kept, "kept");
        assert!(!staged.exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A record that `kepler build` didn't write, such as notes at its path or a file it can't
    /// read as text, stops the build: it is never moved aside or removed, and nothing else is.
    #[test]
    fn a_record_of_someone_else_is_kept() {
        let project = neutral("record-notes");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        no_compile(&project, &out).unwrap();
        std::fs::write(out.join(DATA).join("old"), "").unwrap();
        for (notes, said_part) in [
            (b"personal notes".to_vec(), "names no player"),
            (vec![0xff, 0xfe, 0x00], "can't be read"),
        ] {
            std::fs::write(out.join(PLAYER), &notes).unwrap();
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("rebuilt over a record of someone else");
            };
            assert_eq!(code, FAILED);
            assert!(said.contains(said_part), "{said}");
            assert_eq!(std::fs::read(out.join(PLAYER)).unwrap(), notes);
            assert!(out.join(DATA).join("old").exists());

            // The check in the install too, for a record written after the first one.
            let staged = fresh_folder(&out, STAGED).unwrap();
            let said = install(&out, "alpha", None, &staged).unwrap_err();
            assert!(said.contains(said_part), "{said}");
            assert_eq!(std::fs::read(out.join(PLAYER)).unwrap(), notes);
            assert!(out.join(DATA).join("old").exists());
            assert!(!staged.exists());
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A folder at the path of the recorded player is someone else's: the build stops, and the
    /// record and the folder stay.
    #[test]
    fn a_recorded_folder_is_kept() {
        let project = neutral("record-folder-player");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        no_compile(&project, &out).unwrap();
        std::fs::create_dir_all(out.join("alpha")).unwrap();
        std::fs::write(out.join("alpha").join("mine.txt"), "kept").unwrap();
        std::fs::write(out.join(PLAYER), "alpha").unwrap();
        let Err(Failure(_, said)) = no_compile(&project, &out) else {
            panic!("rebuilt beside a recorded folder");
        };
        assert!(said.contains("the record names it"), "{said}");
        assert_eq!(std::fs::read_to_string(out.join(PLAYER)).unwrap(), "alpha");
        let kept = std::fs::read_to_string(out.join("alpha").join("mine.txt")).unwrap();
        assert_eq!(kept, "kept");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A record that names a path, not a player, is never followed.
    #[test]
    fn the_record_names_only_a_player() {
        assert!(player_file("alpha"));
        assert!(player_file(&format!(
            "a-b_c{}",
            std::env::consts::EXE_SUFFIX
        )));
        for wrong in [
            "",
            "../alpha",
            "/etc/passwd",
            "a/b",
            DATA,
            "src",
            "target",
            "a.b",
        ] {
            assert!(!player_file(wrong), "{wrong}");
        }
    }

    /// Two folders that link to each other are a loop too: the build stops instead of copying
    /// them without end.
    #[cfg(unix)]
    #[test]
    fn links_between_sibling_folders_are_a_loop() {
        use std::os::unix::fs::symlink;
        let project = neutral("siblings");
        let scratch = project.parent().unwrap().to_owned();
        std::fs::create_dir_all(project.join("a")).unwrap();
        std::fs::create_dir_all(project.join("b")).unwrap();
        symlink(project.join("b"), project.join("a/link")).unwrap();
        symlink(project.join("a"), project.join("b/link")).unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &scratch.join("out")) else {
            panic!("copied a loop");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("a loop"), "{said}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// `--help` only prints the usage, also after a project.
    #[test]
    fn help_builds_nothing() {
        let mut args = Parser::from_iter(["build", "/nowhere/game", "--help", "--no-compile"]);
        let options = parse(&mut args).unwrap();
        assert!(options.help);
        assert_eq!(build(options).ok(), Some(DONE));
    }

    fn no_compile(project: &Path, out: &Path) -> Result<u8, Failure> {
        build(Options {
            project: Some(project.to_owned()),
            out: Some(out.to_owned()),
            no_compile: true,
            ..Options::default()
        })
    }

    /// A build whose data folder would be the project itself stops before it writes.
    #[test]
    fn the_project_is_never_replaced() {
        let game = neutral("itself");
        let scratch = game.parent().unwrap().to_owned();
        let project = scratch.join(DATA);
        std::fs::rename(&game, &project).unwrap();
        for out in [
            scratch.clone(),
            project.join(".."),
            project.join("blocks/../.."),
        ] {
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("built into {}", out.display());
            };
            assert_eq!(code, FAILED);
            assert!(said.contains("the project itself"), "{said}");
            assert!(!scratch.join("Cargo.toml").exists());
            loaded(&project);
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A folder with files of its own is left as it is; an earlier build is made again.
    #[test]
    fn only_an_earlier_build_is_replaced() {
        let project = neutral("others");
        let scratch = project.parent().unwrap().to_owned();
        let other = scratch.join("workspace");
        std::fs::create_dir_all(other.join(DATA)).unwrap();
        std::fs::write(other.join("Cargo.toml"), "[package]\nname = \"mine\"\n").unwrap();
        std::fs::write(other.join(DATA).join("notes"), "mine").unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &other) else {
            panic!("built over another crate");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("didn't write"), "{said}");
        assert_eq!(
            std::fs::read_to_string(other.join("Cargo.toml")).unwrap(),
            "[package]\nname = \"mine\"\n"
        );
        assert!(other.join(DATA).join("notes").is_file());
        assert!(!other.join("src").exists());

        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        std::fs::write(out.join(DATA).join("stale"), "").unwrap();
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!out.join(DATA).join("stale").exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// `--out` is judged where the writes land: `a/missing/..` is `a`, with its own files.
    #[test]
    fn a_missing_folder_then_dot_dot_is_judged_as_its_parent() {
        let project = neutral("dotdot");
        let scratch = project.parent().unwrap().to_owned();
        let other = scratch.join("workspace");
        std::fs::create_dir_all(other.join(DATA)).unwrap();
        std::fs::write(other.join("Cargo.toml"), "[package]\nname = \"mine\"\n").unwrap();
        std::fs::write(other.join(DATA).join("notes"), "mine").unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &other.join("missing/..")) else {
            panic!("built over another crate");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("didn't write"), "{said}");
        assert_eq!(
            std::fs::read_to_string(other.join("Cargo.toml")).unwrap(),
            "[package]\nname = \"mine\"\n"
        );
        assert!(other.join(DATA).join("notes").is_file());
        assert!(!other.join("missing").exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// `--no-compile` writes the crate and a copy of the project, without its build folders and
    /// without the output folder inside it.
    #[test]
    fn the_crate_and_the_data_are_written() {
        let project = neutral("written");
        std::fs::create_dir_all(project.join("target/debug")).unwrap();
        let out = project.join("out");
        let options = Options {
            project: Some(project.clone()),
            out: Some(out.clone()),
            no_compile: true,
            ..Options::default()
        };
        assert_eq!(build(options).ok(), Some(DONE));
        assert!(out.join("Cargo.toml").is_file());
        assert!(out.join("Cargo.lock").is_file());
        assert!(out.join("src/main.rs").is_file());
        let data = out.join(DATA);
        assert!(data.join("project.toml").is_file());
        assert!(data.join("blocks/drift/block.toml").is_file());
        assert!(!data.join("target").exists());
        assert!(!data.join("out").exists());
        loaded(&data);
        std::fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    #[test]
    fn the_project_folder_is_needed() {
        let mut args = Parser::from_iter(["build", "--no-compile"]);
        let Err(Failure(code, _)) = parse(&mut args) else {
            panic!("parsed without a project");
        };
        assert_eq!(code, crate::play::USED_WRONG);
    }
}
