//! `kepler build`: a native player for a project, with the code of its blocks linked to the engine
//! (decision 0012), like an export. The generated crate only lists the project's blocks: the engine
//! holds no game.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use lexopt::{Arg, Parser, ValueExt as _};

use crate::package::{self, Kind};
use crate::play::{DONE, FAILED, Failure, exit, wrong};
use crate::web;

const USAGE: &str = "usage: kepler build <project folder> [--target <target>] [--out <folder>]
                    [--no-compile]

  Makes the package of the project for a platform, ready to ship: its player, with the script
  crate of each block with systems linked in as native code, and the files of the project that
  the player reads. The player plays the project as `kepler play` does in the wasm sandbox, with
  the same state hashes, and cooks nothing. Use `kepler play` while you edit, and this to ship.

  --target <target>  the platform, by default the one this runs on. A native target builds only
                     on its own system:
                       linux    a folder with the program and its data, for a tarball
                       windows  a folder with the .exe and its data, for a zip
                       macos    an .app bundle with its Info.plist and its data
                       web      what the web player reads: the project's files, its blocks cooked
                                to wasm, and their list, project.json. `node
                                apps/player/web/run.mjs serve <project folder>` does it and serves
                                them next to the page
                       ios, android  not yet: they need their own toolchains
  --out <folder>     where it goes, by default build/<project name>, or build/<project name>-web
                     for the web. A native build writes there the crate that links the player,
                     and the package in the folder named by its target, such as linux/
  --no-compile       cooks the blocks, writes the crate and the package's data, but doesn't
                     compile the player
  --web              the same as --target web

Exit codes:
  0  built
  1  the project can't be built
  2  wrong arguments";

/// The list of the files that `kepler build` made in the output folder, with their hashes: a
/// rebuild removes those and nothing else. A crate name holds no `.`, so no player takes this
/// name.
const LIST: &str = "kepler-build.txt";
/// The first line of [`LIST`].
const LISTED: &str = "# Made by `kepler build`: the files it made here, with their SHA-256. A \
                      rebuild removes them while they match, and stops at any other file.";
/// Cargo's build folder beside the crate. Cargo makes and keeps it: a build never removes it.
const CARGO_TARGET: &str = "target";

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(build), "build")
}

#[derive(Debug, Default)]
struct Options {
    help: bool,
    project: Option<PathBuf>,
    out: Option<PathBuf>,
    no_compile: bool,
    web: bool,
    target: Option<String>,
    /// The cargo to run, else `$CARGO` or `cargo`. Tests set it; no flag does.
    cargo: Option<PathBuf>,
    /// How to cook, else in the folder of `kepler play`. Tests set it; no flag does.
    cook: Option<Cooking>,
}

/// How the blocks cook, for their hash.
#[derive(Debug)]
enum Cooking {
    /// In this folder, as `kepler play` does.
    In(PathBuf),
    /// Not at all, for tests that aren't about the hash: a cook takes seconds. The module is then
    /// the script crate's manifest.
    #[cfg(test)]
    Free,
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
            Arg::Long("web") => options.web = true,
            Arg::Long("target") => options.target = Some(args.value()?.string()?),
            Arg::Value(value) if options.project.is_none() => options.project = Some(value.into()),
            other => return Err(other.unexpected().into()),
        }
    }
    if !options.help && options.project.is_none() {
        return Err(wrong("name the folder of the project"));
    }
    if options.web {
        if options.target.as_ref().is_some_and(|t| t != "web") {
            return Err(wrong("--web or --target, not both"));
        }
        options.target = Some("web".to_owned());
    }
    if options.no_compile && options.target.as_deref() == Some("web") {
        return Err(wrong("--web or --no-compile, not both"));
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
    let target = options.target.as_deref().or(options.web.then_some("web"));
    let format = match target {
        Some(target) => package::format(target).map_err(wrong)?,
        None => package::here().ok_or_else(|| {
            failed(format!(
                "no package is made on {} yet; name a --target",
                std::env::consts::OS
            ))
        })?,
    };
    let (target, here) = (format.target, std::env::consts::OS);
    let native = match &format.kind {
        Kind::Web => {
            let out =
                (options.out).unwrap_or_else(|| Path::new("build").join(format!("{name}-web")));
            return build_web(&folder, &out);
        }
        Kind::Native(native) if native.os == here => native,
        Kind::Native(native) => {
            return Err(failed(format!(
                "--target {target}: builds only on {}, and this is {here}. Run `kepler build` there",
                native.os
            )));
        }
        Kind::Later(what) => return Err(failed(format!("--target {target}: would be {what}"))),
    };
    let program = package::filled(native.program, &name, &project.name, false);
    let server = package::filled(native.server, &name, &project.name, false);
    let data = package::filled(native.data, &name, &project.name, false);
    let out = options
        .out
        .unwrap_or_else(|| Path::new("build").join(&name));
    // The folder the writes land in: `a/missing/..` is `a`, once `missing` exists.
    let out = resolved(&out).map_err(failed)?;
    let cook = match options.cook {
        Some(cook) => cook,
        None => Cooking::In(crate::project::cook_folder(&folder).map_err(|f| failed(f.1))?),
    };
    let blocks = linked(&folder, &project, &cook).map_err(failed)?;
    let earlier = earlier_build(&folder, &out).map_err(failed)?;
    remove_build(&out, &earlier).map_err(failed)?;
    // The earlier player went too: it was linked for other data.
    let mut made = vec![];
    let shipped = target;
    let beside = Beside {
        data: package::data_from_program(&program, &data),
        server_data: package::data_from_program(&server, &data),
        player: package::data_from_program(&server, &program),
    };
    let written = write_crate(&out, &name, &blocks, &beside, &mut made)
        .and_then(|()| write_data(&folder, &out, &format!("{shipped}/{data}"), &mut made))
        .and_then(|()| {
            let files = package::files(native, &name, &project.name);
            write_files(&out, shipped, &files, &mut made)
        });
    // Also after a failed step, so that a rebuild removes what this one made.
    list(&out, &made).map_err(failed)?;
    written.map_err(failed)?;
    if options.no_compile {
        println!("wrote {}", out.display());
        return Ok(DONE);
    }
    let cargo = options.cargo.unwrap_or_else(|| {
        std::env::var_os("CARGO")
            .unwrap_or_else(|| "cargo".into())
            .into()
    });
    let file = format!("{shipped}/{program}");
    let server_name = format!("{name}-server");
    let rustc = std::env::var_os("RUSTC").map_or_else(|| "rustc".into(), PathBuf::from);
    let copied = host_target(&rustc)
        .and_then(|host| compile(&cargo, &out, &host, &[&name, &server_name]))
        .and_then(|built| {
            copy_file(&built[0], &out, &file, &mut made)?;
            copy_file(&built[1], &out, &format!("{shipped}/{server}"), &mut made)
        });
    // Again, since cargo may have changed the lock file, also when it then failed.
    list(&out, &made).map_err(failed)?;
    copied.map_err(failed)?;
    println!(
        "built {}: ship {}",
        out.join(file).display(),
        out.join(shipped).display()
    );
    Ok(DONE)
}

/// Writes the files of the project in `folder` for a web page to `out`, see [`web`].
fn build_web(folder: &Path, out: &Path) -> Result<u8, Failure> {
    let failed = |why: String| Failure(FAILED, why);
    let out = resolved(out).map_err(failed)?;
    let files = web::files(folder, &crate::games::Start::read(folder)?)?;
    let earlier = earlier_build(folder, &out).map_err(failed)?;
    remove_build(&out, &earlier).map_err(failed)?;
    std::fs::create_dir_all(&out).map_err(|e| failed(format!("{}: {e}", out.display())))?;
    let mut made = vec![];
    let written =
        write_file(&out, web::LIST, web::list(&files).as_bytes(), &mut made).and_then(|()| {
            files.iter().try_for_each(|(name, bytes)| {
                write_file(&out, &format!("{}/{name}", web::FILES), bytes, &mut made)
            })
        });
    list(&out, &made).map_err(failed)?;
    written.map_err(failed)?;
    println!("wrote {}", out.display());
    Ok(DONE)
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
    /// The hash of its module as `kepler play` cooks it, which names this code in the header of a
    /// replay, as in the wasm sandbox. It follows what the compiler read, and nothing else.
    code: u64,
}

/// The script crate of each block of `project` with systems, in the project's order, cooked in
/// as `cook` says. A crate that doesn't cook is refused: the sandbox couldn't play it either.
fn linked(
    folder: &Path,
    project: &kepler_project::Project,
    cook: &Cooking,
) -> Result<Vec<Linked>, String> {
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
        let module = match cook {
            Cooking::In(cook) => {
                crate::project::cooked(&manifest, cook, &block.name).map_err(|f| f.1)?
            }
            #[cfg(test)]
            Cooking::Free => text.into_bytes(),
        };
        let code = xxhash_rust::xxh3::xxh3_64(&module);
        let next = Linked::new(&block.name, package, path, code, &blocks);
        blocks.push(next);
    }
    Ok(blocks)
}

impl Linked {
    /// The block `block` with the script crate `package` in `path`, whose module hashes to
    /// `code`, after `blocks`: the same alias as a block of `blocks` with that crate, else a new
    /// one.
    fn new(block: &str, package: String, path: PathBuf, code: u64, blocks: &[Linked]) -> Self {
        let alias = blocks
            .iter()
            .find(|b| b.path == path)
            .map_or_else(|| alias(&package, blocks), |b| b.alias.clone());
        Linked {
            block: block.to_owned(),
            package,
            path,
            alias,
            code,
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
    // The player goes beside its data folder, `project`, and a crate's folders keep their names.
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("project-{name}")
    } else if [
        "project",
        "src",
        "target",
        "test",
        "kepler",
        "kepler-player",
    ]
    .contains(&name)
    {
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

/// The files of an earlier build in `out`, which a new build may remove, checked before anything
/// is written or removed. `out` must be new, empty or hold only an earlier build: the files its
/// list names, each as it was made, and cargo's build folder. Any other file, or a listed one
/// that changed, stops the build, and nothing in `out` is touched. `out` must not hold the
/// project in `folder` either.
fn earlier_build(folder: &Path, out: &Path) -> Result<Vec<String>, String> {
    let source = std::fs::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    if source.starts_with(out) {
        return Err(format!(
            "{}: holds the project itself; choose another --out",
            out.display()
        ));
    }
    match out.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(format!("{}: {e}", out.display())),
        Ok(meta) if !meta.is_dir() => {
            return Err(format!(
                "{}: not a folder; choose another --out",
                out.display()
            ));
        }
        Ok(_) => {}
    }
    let record = out.join(LIST);
    let listed = match record.symlink_metadata() {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut entries =
                std::fs::read_dir(out).map_err(|e| format!("{}: {e}", out.display()))?;
            return if entries.next().is_none() {
                Ok(vec![])
            } else {
                Err(format!(
                    "{}: holds files that `kepler build` didn't make; choose an empty or new --out",
                    out.display()
                ))
            };
        }
        Ok(meta) if meta.is_file() => std::fs::read_to_string(&record)
            .ok()
            .and_then(|text| parse_list(&text)),
        _ => None,
    };
    let Some(listed) = listed else {
        return Err(format!(
            "{}: not a list that `kepler build` wrote; choose an empty or new --out",
            record.display()
        ));
    };
    check_build(out, "", &listed)?;
    Ok(listed.into_keys().collect())
}

/// The files that the list `text` names, with their hashes, or `None` if `kepler build` didn't
/// write it. Each is a path inside the output folder, outside cargo's build folder.
fn parse_list(text: &str) -> Option<BTreeMap<String, String>> {
    let mut lines = text.lines();
    if lines.next()? != LISTED {
        return None;
    }
    let mut listed = BTreeMap::new();
    for line in lines {
        let (hash, path) = line.split_once("  ")?;
        let hex = hash.len() == 64
            && hash
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c));
        let parts: Vec<&str> = path.split('/').collect();
        let inside = parts
            .iter()
            .all(|p| !p.is_empty() && *p != "." && *p != ".." && !p.contains(['\\', ':']))
            && ![LIST, CARGO_TARGET].contains(&parts[0]);
        if !hex || !inside {
            return None;
        }
        listed.insert(path.to_owned(), hash.to_owned());
    }
    Some(listed)
}

/// Checks that each entry of the folder `relative` in `out` is a file of `listed`, as it was
/// made, or a folder that holds one.
fn check_build(
    out: &Path,
    relative: &str,
    listed: &BTreeMap<String, String>,
) -> Result<(), String> {
    let folder = out.join(relative);
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let theirs = |path: &Path, what: &str| {
        Err(format!(
            "{}: {what}; move it away, or choose another --out",
            path.display()
        ))
    };
    let mut entries: Vec<_> = std::fs::read_dir(&folder)
        .map_err(|e| failed(&folder, e))?
        .collect::<Result<_, _>>()
        .map_err(|e| failed(&folder, e))?;
    entries.sort_by_key(std::fs::DirEntry::file_name);
    for entry in entries {
        let path = entry.path();
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            return theirs(&path, "`kepler build` didn't make it");
        };
        if relative.is_empty() && (name == LIST || name == CARGO_TARGET) {
            continue;
        }
        let file = if relative.is_empty() {
            name
        } else {
            format!("{relative}/{name}")
        };
        let meta = path.symlink_metadata().map_err(|e| failed(&path, e))?;
        if meta.is_dir() {
            let inside = format!("{file}/");
            let holds = listed
                .range(inside.clone()..)
                .next()
                .is_some_and(|(p, _)| p.starts_with(&inside));
            if !holds {
                return theirs(&path, "`kepler build` didn't make it");
            }
            check_build(out, &file, listed)?;
            continue;
        }
        match listed.get(&file) {
            None => return theirs(&path, "`kepler build` didn't make it"),
            Some(hash) if !meta.is_file() || sha256(&path)? != *hash => {
                return theirs(&path, "changed since `kepler build` made it");
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// Removes the files `listed` of an earlier build from `out`, then the folders that held them,
/// which [`earlier_build`] found to hold nothing else.
fn remove_build(out: &Path, listed: &[String]) -> Result<(), String> {
    let gone = |result: std::io::Result<()>, path: &Path| match result {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(format!("{}: {e}", path.display()))
        }
        _ => Ok(()),
    };
    let mut folders = BTreeSet::new();
    for file in listed {
        let path = out.join(file);
        gone(std::fs::remove_file(&path), &path)?;
        let mut parts: Vec<&str> = file.split('/').collect();
        parts.pop();
        while !parts.is_empty() {
            folders.insert(parts.join("/"));
            parts.pop();
        }
    }
    // The deepest first.
    let mut folders: Vec<String> = folders.into_iter().collect();
    folders.sort_by_key(|f| std::cmp::Reverse(f.matches('/').count()));
    for folder in folders {
        let path = out.join(folder);
        gone(std::fs::remove_dir(&path), &path)?;
    }
    Ok(())
}

/// Writes the list of the files `made` in `out`, with their hashes as they are now.
fn list(out: &Path, made: &[String]) -> Result<(), String> {
    let mut text = format!("{LISTED}\n");
    for file in made {
        let _ = writeln!(text, "{}  {file}", sha256(&out.join(file))?);
    }
    let record = out.join(LIST);
    std::fs::write(&record, text).map_err(|e| format!("{}: {e}", record.display()))
}

/// The SHA-256 of the file at `path`, in hex.
fn sha256(path: &Path) -> Result<String, String> {
    use sha2::Digest as _;
    let failed = |e: std::io::Error| format!("{}: {e}", path.display());
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let mut hasher = sha2::Sha256::new();
    std::io::copy(&mut file, &mut hasher).map_err(failed)?;
    let mut hex = String::new();
    for byte in hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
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
         [[bin]]\nname = \"{name}\"\npath = \"src/main.rs\"\n\n\
         [[bin]]\nname = \"{name}-server\"\npath = \"src/server.rs\"\n\n\
         [dependencies]\nkepler = {{ path = {} }}\nkepler-player = {{ path = {} }}\n",
        quoted(&engine.join("apps/kepler")),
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

/// Where the programs of a package find what is beside them, from their own folder.
struct Beside {
    /// The project's data, from the player.
    data: String,
    /// The project's data, from the server.
    server_data: String,
    /// The player, from the server.
    player: String,
}

/// The source of a program of the generated crate, `what`, which runs `main` with `NATIVES`: each
/// block's systems, by name.
fn program_rs(blocks: &[Linked], what: &str, main: &str) -> String {
    let mut text = format!(
        "//! Made by `kepler build`: the {what} of a project, with its blocks' systems linked in.\n\
         //! Changed a block's code? Run it again: each number names the code in replays.\n\n\
         const NATIVES: kepler_player::Natives = &[\n",
    );
    for block in blocks {
        let _ = writeln!(
            text,
            "    ({:?}, {}::SCRIPT, {:#018x}),",
            block.block, block.alias, block.code
        );
    }
    let _ = write!(
        text,
        "];\n\nfn main() -> std::process::ExitCode {{\n    {main}\n}}\n"
    );
    text
}

/// The main.rs of the generated crate: it hands each block's systems to the player, with the
/// folder of the project's data, `data`, relative to the program's folder.
fn main_rs(blocks: &[Linked], data: &str) -> String {
    program_rs(
        blocks,
        "player",
        &format!("kepler_player::run_native(NATIVES, {data:?})"),
    )
}

/// The server.rs of the generated crate: the server of the project in the folder `data`, which
/// the program `player` joins, both relative to the server's folder.
fn server_rs(blocks: &[Linked], data: &str, player: &str) -> String {
    program_rs(
        blocks,
        "server",
        &format!("kepler::serve_native(NATIVES, {data:?}, {player:?})"),
    )
}

/// Writes the crate in `out`: see [`manifest`], [`main_rs`] and [`server_rs`].
fn write_crate(
    out: &Path,
    name: &str,
    blocks: &[Linked],
    beside: &Beside,
    made: &mut Vec<String>,
) -> Result<(), String> {
    let engine = engine()?;
    let manifest = manifest(name, &engine, blocks);
    write_file(out, "Cargo.toml", manifest.as_bytes(), made)?;
    let main = main_rs(blocks, &beside.data);
    write_file(out, "src/main.rs", main.as_bytes(), made)?;
    let server = server_rs(blocks, &beside.server_data, &beside.player);
    write_file(out, "src/server.rs", server.as_bytes(), made)?;
    // The engine's versions of its dependencies, which its gates checked.
    copy_file(&engine.join("Cargo.lock"), out, "Cargo.lock", made)
}

/// Makes the file `relative` in `out`, with the folders on its way, and adds it to `made`. No
/// file is ever there before, as the earlier build's files are gone and no other was allowed: a
/// file that came since is never replaced.
fn create(out: &Path, relative: &str, made: &mut Vec<String>) -> Result<std::fs::File, String> {
    let path = out.join(relative);
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    if relative.contains('\n') {
        return Err(format!("{}: a name with a line break", path.display()));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| failed(parent, e))?;
    }
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|e| failed(&path, e))?;
    made.push(relative.to_owned());
    Ok(file)
}

/// Makes the file `relative` in `out` with `text`.
fn write_file(
    out: &Path,
    relative: &str,
    text: &[u8],
    made: &mut Vec<String>,
) -> Result<(), String> {
    use std::io::Write as _;
    create(out, relative, made)?
        .write_all(text)
        .map_err(|e| format!("{}: {e}", out.join(relative).display()))
}

/// Makes the file `relative` in `out` as a copy of `from`, with its permissions: a player stays a
/// program.
fn copy_file(
    from: &Path,
    out: &Path,
    relative: &str,
    made: &mut Vec<String>,
) -> Result<(), String> {
    let failed = |path: &Path, e: std::io::Error| format!("{}: {e}", path.display());
    let mut source = std::fs::File::open(from).map_err(|e| failed(from, e))?;
    let permissions = source
        .metadata()
        .map_err(|e| failed(from, e))?
        .permissions();
    let mut copy = create(out, relative, made)?;
    let to = out.join(relative);
    std::io::copy(&mut source, &mut copy).map_err(|e| failed(&to, e))?;
    std::fs::set_permissions(&to, permissions).map_err(|e| failed(&to, e))
}

/// Writes `files`, each a path and its text, to the folder `to` in `out`.
fn write_files(
    out: &Path,
    to: &str,
    files: &[(String, String)],
    made: &mut Vec<String>,
) -> Result<(), String> {
    (files.iter()).try_for_each(|(path, text)| {
        write_file(out, &format!("{to}/{path}"), text.as_bytes(), made)
    })
}

/// Writes the files of the project in `from` that the player reads to the folder `to` in `out`,
/// as the web build takes them: not the rest of the folder, such as its sources, hidden files or
/// build folders.
fn write_data(from: &Path, out: &Path, to: &str, made: &mut Vec<String>) -> Result<(), String> {
    let (_, files) = web::named(from).map_err(|f| f.1)?;
    files
        .iter()
        .try_for_each(|(name, bytes)| write_file(out, &format!("{to}/{name}"), bytes, made))
}

/// The target of this system, as `rustc` names it, such as `x86_64-unknown-linux-gnu`. It runs
/// where cargo runs, so that rustup picks the same toolchain.
fn host_target(rustc: &Path) -> Result<String, String> {
    let said = Command::new(rustc)
        .arg("-vV")
        .output()
        .map_err(|e| format!("can't run rustc to learn this system's target: {e}"))?;
    host_of(&String::from_utf8_lossy(&said.stdout))
        .filter(|_| said.status.success())
        .ok_or_else(|| "`rustc -vV` named no host target".to_owned())
}

/// The host target in what `rustc -vV` says.
fn host_of(said: &str) -> Option<String> {
    said.lines()
        .find_map(|line| line.strip_prefix("host: "))
        .map(|host| host.trim().to_owned())
        .filter(|host| !host.is_empty())
}

/// Compiles the crate in `out` for release, for the target `host`: where cargo put each program
/// of `names`. The target is named, so that `CARGO_BUILD_TARGET` or a Cargo config can't build
/// for another system the package of this one.
fn compile(cargo: &Path, out: &Path, host: &str, names: &[&str]) -> Result<Vec<PathBuf>, String> {
    let run = Command::new(cargo)
        .args([
            "build",
            "--release",
            "--message-format=json-render-diagnostics",
            "--target",
            host,
            "--manifest-path",
        ])
        .arg(out.join("Cargo.toml"))
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if !run.status.success() {
        return Err(format!("cargo couldn't build {}", out.display()));
    }
    let messages = String::from_utf8_lossy(&run.stdout);
    (names.iter())
        .map(|name| {
            executable(&messages, name).ok_or_else(|| {
                format!(
                    "cargo built {} but named no program `{name}`",
                    out.display()
                )
            })
        })
        .collect()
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

    /// The native package of the system that the tests run on.
    fn native_here() -> (&'static str, &'static package::Native) {
        let format = package::here().expect("a package for this system");
        let Kind::Native(native) = &format.kind else {
            panic!("{} isn't native", format.target);
        };
        (format.target, native)
    }

    /// The data of the package in `out`, of the project `name`.
    fn data(out: &Path, name: &str) -> PathBuf {
        let (target, native) = native_here();
        out.join(target)
            .join(package::filled(native.data, name, name, false))
    }

    /// The program of the package in `out`, of the project `name`, relative to `out`.
    fn program(name: &str) -> String {
        let (target, native) = native_here();
        format!(
            "{target}/{}",
            package::filled(native.program, name, name, false)
        )
    }

    /// The server of the package in `out`, of the project `name`, relative to `out`.
    fn server(name: &str) -> String {
        let (target, native) = native_here();
        format!(
            "{target}/{}",
            package::filled(native.server, name, name, false)
        )
    }

    /// The neutral project's name.
    const NAME: &str = "drift-field";

    /// Copies the folder `from` to `to`, all of it.
    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                copy_tree(&path, &to.join(entry.file_name()));
            } else {
                std::fs::copy(&path, to.join(entry.file_name())).unwrap();
            }
        }
    }

    /// Adds a document that the project reads to its folder `entities`.
    fn add_document(project: &Path, file: &str) {
        let text = "$schema: https://ugas.jbltx.com/v1.0.0-draft.37/schemas/gameplay_tag.json\n\
                    tags:\n  - tag: State.Added\n    description: Added by a test\n    \
                    allowMultiple: false\n";
        std::fs::write(project.join("entities").join(file), text).unwrap();
    }

    /// The neutral project of the runtime's tests, in a folder of its own, whose block names its
    /// script crate as its code instead of a wasm file.
    fn neutral(name: &str) -> PathBuf {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let project = scratch.join("game");
        copy_tree(&engine_path(RUNTIME), &project);
        let manifest = project.join("project.toml");
        let text = std::fs::read_to_string(&manifest).unwrap();
        let text = text.replace("blocks/drift/drift.wasm", &format!("{DRIFT}/Cargo.toml"));
        std::fs::write(&manifest, text).unwrap();
        // Out of the engine's workspace, the crate needs one of its own to cook.
        let script = project.join(DRIFT);
        let sdk = engine_path("sdk");
        let text = format!(
            "[workspace]\n[package]\nname = \"kepler-runtime-test-drift\"\nversion = \"0.0.0\"\n\
             edition = \"2024\"\n[dependencies]\nkepler-sdk = {{ path = {sdk:?} }}\n"
        );
        std::fs::write(script.join("Cargo.toml"), text).unwrap();
        std::fs::copy(engine_path("Cargo.lock"), script.join("Cargo.lock")).unwrap();
        lock(&script);
        project
    }

    /// Writes the lock file of the crate in `folder` again, after a change of its dependencies.
    /// It keeps the engine's versions, without the crates that the script doesn't need.
    fn lock(folder: &Path) {
        let output = Command::new(env!("CARGO"))
            .args(["metadata", "--format-version", "1", "--offline"])
            .current_dir(folder)
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{said}");
    }

    /// Where a test of the hash cooks: a folder for each, as cooks in one folder take turns. The
    /// tests of the build's files don't cook.
    fn cook(test: &str) -> Cooking {
        Cooking::In(std::env::temp_dir().join(format!("kepler-build-cook-{test}")))
    }

    /// The hash that `kepler build` writes for the one block of `project`, cooked in the folder
    /// of `test`.
    fn code(project: &Path, test: &str) -> Result<u64, String> {
        let blocks = linked(project, &loaded(project), &cook(test))?;
        Ok(blocks[0].code)
    }

    const RUNTIME: &str = "crates/sim/runtime/tests/project";
    /// The drift block's script crate, in the project.
    const DRIFT: &str = "blocks/drift/systems/drift";

    /// The crate lists the project's one block, and nothing of the game.
    #[test]
    fn the_crate_links_the_player_and_each_block() {
        let folder = neutral("links");
        let script = folder.join(DRIFT).join("Cargo.toml");
        // The bytes that `kepler play` cooks, in a folder of its own.
        let play = std::env::temp_dir().join("kepler-build-play");
        let wasm = crate::project::cooked(&script, &play, "drift").unwrap();
        let blocks = linked(&folder, &loaded(&folder), &cook("links")).unwrap();
        assert_eq!(
            blocks,
            [Linked {
                block: "drift".into(),
                package: "kepler-runtime-test-drift".into(),
                path: std::fs::canonicalize(folder.join(DRIFT)).unwrap(),
                alias: "block_kepler_runtime_test_drift".into(),
                code: xxhash_rust::xxh3::xxh3_64(&wasm),
            }]
        );
        let main = main_rs(&blocks, "project");
        let line = format!(
            "(\"drift\", block_kepler_runtime_test_drift::SCRIPT, {:#018x}),",
            blocks[0].code
        );
        assert!(main.contains(&line), "{main}");
        assert!(
            main.contains("kepler_player::run_native(NATIVES, \"project\")"),
            "{main}"
        );
        let manifest = manifest("drift-field", &engine().unwrap(), &blocks);
        let table: toml::Table = toml::from_str(&manifest).unwrap();
        let dependencies = table["dependencies"].as_table().unwrap();
        let keys: Vec<&str> = dependencies.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            ["kepler", "kepler-player", "block_kepler_runtime_test_drift"]
        );
        let bins: Vec<&str> = table["bin"]
            .as_array()
            .unwrap()
            .iter()
            .map(|bin| bin["name"].as_str().unwrap())
            .collect();
        assert_eq!(bins, ["drift-field", "drift-field-server"]);
        let server = server_rs(&blocks, "project", "drift-field");
        assert!(server.contains(&line), "{server}");
        assert!(
            server.contains("kepler::serve_native(NATIVES, \"project\", \"drift-field\")"),
            "{server}"
        );
        assert!(table.contains_key("workspace"), "{manifest}");
    }

    /// The hash follows the code that the compiler reads, not the folder, a file that no build
    /// reads or a build folder.
    #[test]
    fn the_hash_follows_only_the_compiled_code() {
        let code = |project: &Path| code(project, "same");
        let first = neutral("hash-a");
        let second = neutral("hash-b");
        let same = code(&first).unwrap();
        assert_eq!(code(&second).unwrap(), same, "another folder");

        let script = second.join(DRIFT);
        std::fs::write(script.join("README.md"), "notes").unwrap();
        std::fs::write(script.join("src/drift.rs~"), "a backup").unwrap();
        std::fs::create_dir_all(script.join("target/release")).unwrap();
        std::fs::write(script.join("target/release/drift"), "built").unwrap();
        assert_eq!(code(&second).unwrap(), same, "unrelated files");
        for folder in [&first, &second] {
            std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
        }
    }

    /// A changed system or a linked file's contents give another hash.
    #[test]
    fn the_hash_follows_the_compiled_code() {
        let code = |project: &Path| code(project, "changed");
        let project = neutral("hash-c");
        let same = code(&project).unwrap();
        let script = project.join(DRIFT);
        let system = script.join("src/drift.rs");
        let text = std::fs::read_to_string(&system).unwrap();
        std::fs::write(&system, text.replace("+ 1.0", "+ 2.0")).unwrap();
        let changed = code(&project).unwrap();
        assert_ne!(changed, same, "a changed system");

        // A source file that is a link counts by what it leads to.
        #[cfg(unix)]
        {
            std::fs::rename(&system, script.join("drift.txt")).unwrap();
            std::os::unix::fs::symlink("../drift.txt", &system).unwrap();
            assert_eq!(code(&project).unwrap(), changed, "a link to the same code");
            std::fs::write(script.join("drift.txt"), &text).unwrap();
            assert_eq!(code(&project).unwrap(), same, "a link to other code");
        }
        std::fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    /// Code that the sandbox can't name by its module isn't built: a crate that depends on another
    /// crate than the engine's `kepler-sdk`, whose changes no hash would follow.
    #[test]
    fn a_path_dependency_is_refused() {
        let project = neutral("path-dependency");
        let other = project.parent().unwrap().join("other");
        std::fs::create_dir_all(other.join("src")).unwrap();
        std::fs::write(
            other.join("Cargo.toml"),
            "[package]\nname = \"other\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        std::fs::write(other.join("src/lib.rs"), "#![no_std]\n").unwrap();
        let manifest = project.join(DRIFT).join("Cargo.toml");
        let mut text = std::fs::read_to_string(&manifest).unwrap();
        let _ = writeln!(text, "other = {{ path = {:?} }}", other);
        std::fs::write(&manifest, text).unwrap();
        lock(&project.join(DRIFT));
        let said = code(&project, "path").unwrap_err();
        assert!(said.starts_with("the block `drift` doesn't cook"), "{said}");
        assert!(said.contains("depends on other"), "{said}");
        std::fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    /// A native build needs the script crate: a block that brings only a wasm file can't link.
    #[test]
    fn a_block_with_only_wasm_can_not_link() {
        let folder = engine_path(RUNTIME);
        let said = linked(&folder, &loaded(&folder), &Cooking::Free).unwrap_err();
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
        // The generated crate depends on the engine's crates of those names.
        assert_eq!(crate_name("Kepler"), "kepler-player");
        assert_eq!(crate_name("kepler-player"), "kepler-player-player");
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
            let linked = Linked::new(block, package.into(), path.into(), 0, &blocks);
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
                "kepler",
                "kepler-player",
                "block_moves",
                "block_more_moves",
                "block_more_moves_2",
                "block_kepler_player",
                "block_type",
                "block_block_moves",
            ]
        );
        for (key, dependency) in dependencies.iter().skip(2) {
            let package = dependency["package"].as_str().unwrap();
            assert_ne!(key, package, "{manifest}");
        }
        assert_eq!(
            dependencies["block_more_moves_2"]["package"].as_str(),
            Some("more_moves")
        );
        let main = main_rs(&blocks, "project");
        for line in [
            "(\"a\", block_moves::SCRIPT, 0x0000000000000000),",
            "(\"b\", block_moves::SCRIPT, 0x0000000000000000),",
            "(\"c\", block_more_moves::SCRIPT, 0x0000000000000000),",
            "(\"d\", block_more_moves_2::SCRIPT, 0x0000000000000000),",
            "(\"e\", block_kepler_player::SCRIPT, 0x0000000000000000),",
            "(\"f\", block_type::SCRIPT, 0x0000000000000000),",
            "(\"g\", block_block_moves::SCRIPT, 0x0000000000000000),",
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

    /// A stand-in for cargo in `folder`: a shell script that runs `body`.
    #[cfg(unix)]
    fn fake_cargo(folder: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let path = folder.join("cargo");
        let text = folder.join("cargo.sh");
        std::fs::write(&text, format!("#!/bin/sh\n{body}\n")).unwrap();
        // A child writes the program: a thread that forks while this one holds the file open for
        // writing would keep it open, and running the program would fail as a busy text file.
        let copied = Command::new("cp").arg(&text).arg(&path).status().unwrap();
        assert!(copied.success());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    /// The package holds the files that the player reads, as the web build takes them: not the
    /// sources of the blocks' code, a hidden file, a file that the project doesn't name or one
    /// behind a link.
    #[test]
    fn the_package_holds_only_what_the_player_reads() {
        let project = neutral("only-read");
        let scratch = project.parent().unwrap().to_owned();
        std::fs::write(project.join("notes.txt"), "mine").unwrap();
        std::fs::write(project.join(".token"), "secret").unwrap();
        #[cfg(unix)]
        {
            std::fs::write(scratch.join("secret"), "private").unwrap();
            std::os::unix::fs::symlink(scratch.join("secret"), project.join("entities/key"))
                .unwrap();
        }
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let data = data(&out, NAME);
        assert!(data.join("project.toml").is_file());
        assert!(data.join("entities/field.yaml").is_file());
        assert!(data.join(format!("{DRIFT}/Cargo.toml")).is_file());
        for left in [
            &format!("{DRIFT}/src"),
            "notes.txt",
            ".token",
            "entities/key",
        ] {
            assert!(!data.join(left).exists(), "{left} was shipped");
        }
        loaded(&data);
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A fake cargo in `scratch` that says it built the player `name` from `built`, and its
    /// server `<name>-server` from the same file.
    #[cfg(unix)]
    fn cargo_for(scratch: &Path, name: &str, built: &Path) -> PathBuf {
        let said = |name: &str| {
            format!(
                r#"echo '{{"reason":"compiler-artifact","target":{{"name":"{name}"}},"executable":"{}"}}'"#,
                built.display()
            )
        };
        fake_cargo(
            scratch,
            &format!("{}\n{}", said(name), said(&format!("{name}-server"))),
        )
    }

    /// The files that the list in `out` names.
    fn listed(out: &Path) -> Vec<String> {
        let text = std::fs::read_to_string(out.join(LIST)).unwrap();
        parse_list(&text).unwrap().into_keys().collect()
    }

    /// A build of `project` into `out` that `cargo` compiles.
    fn compiled(project: &Path, out: &Path, cargo: PathBuf) -> Result<u8, Failure> {
        build(Options {
            project: Some(project.to_owned()),
            out: Some(out.to_owned()),
            cargo: Some(cargo),
            cook: Some(Cooking::Free),
            ..Options::default()
        })
    }

    /// A target for the tests of [`compile`].
    const HOST: &str = "x86_64-unknown-linux-gnu";

    /// Cargo builds for the target that rustc names this system, whatever Cargo's settings say:
    /// the package is this system's.
    #[cfg(unix)]
    #[test]
    fn cargo_builds_for_this_system() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        std::fs::create_dir_all(&scratch).unwrap();
        let said = scratch.join("args");
        let cargo = fake_cargo(&scratch, &format!("echo \"$@\" > {}", quoted(&said)));
        let _ = compile(&cargo, &scratch, "some-host-triple", &["game"]);
        let args = std::fs::read_to_string(&said).unwrap();
        assert!(args.contains("--target some-host-triple "), "{args}");

        let rustc = std::env::var_os("RUSTC").map_or_else(|| "rustc".into(), PathBuf::from);
        let host = host_target(&rustc).unwrap();
        // Not its architecture: Rust's own name for it can differ, such as x86 for i686.
        let parts = host.split('-').count();
        assert!(parts >= 2 && !host.contains(char::is_whitespace), "{host}");
        let said = host_target(&scratch.join("no-rustc")).unwrap_err();
        assert!(said.starts_with("can't run rustc"), "{said}");
        let said = host_target(&fake_cargo(&scratch, "exit 1")).unwrap_err();
        assert!(said.contains("named no host target"), "{said}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    #[test]
    fn the_host_is_what_rustc_names() {
        let said = "rustc 1.100.0\nbinary: rustc\nhost: aarch64-apple-darwin\nrelease: 1.100.0\n";
        assert_eq!(host_of(said).as_deref(), Some("aarch64-apple-darwin"));
        assert_eq!(host_of("rustc 1.100.0\nhost: \n"), None);
        assert_eq!(host_of(""), None);
    }

    /// The program is where cargo said; a failed or silent cargo is said.
    #[cfg(unix)]
    #[test]
    fn cargo_says_where_the_player_is() {
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-compile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let out = scratch.join("out");
        std::fs::create_dir_all(&out).unwrap();
        let built = scratch.join("elsewhere/game");
        assert_eq!(
            compile(
                &cargo_for(&scratch, "game", &built),
                &out,
                HOST,
                &["game", "game-server"]
            )
            .unwrap(),
            [built.clone(), built]
        );
        let said = compile(&fake_cargo(&scratch, "true"), &out, HOST, &["game"]).unwrap_err();
        assert!(said.contains("named no program `game`"), "{said}");
        let said = compile(&fake_cargo(&scratch, "exit 101"), &out, HOST, &["game"]).unwrap_err();
        assert!(said.starts_with("cargo couldn't build"), "{said}");
        let said = compile(&scratch.join("no-cargo"), &out, HOST, &["game"]).unwrap_err();
        assert!(said.starts_with("can't run cargo"), "{said}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// The player is copied from where cargo said, still a program, and the list names it with
    /// the crate and the data.
    #[cfg(unix)]
    #[test]
    fn the_player_is_copied_from_what_cargo_built() {
        use std::os::unix::fs::PermissionsExt as _;
        let project = neutral("player");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let name = crate_name(&loaded(&project).name);
        let built = scratch.join("elsewhere/player");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "the player").unwrap();
        std::fs::set_permissions(&built, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cargo = cargo_for(&scratch, &name, &built);
        assert_eq!(compiled(&project, &out, cargo).ok(), Some(DONE));
        let player = out.join(program(&name));
        assert_eq!(std::fs::read_to_string(&player).unwrap(), "the player");
        let served = out.join(server(&name));
        assert_eq!(std::fs::read_to_string(&served).unwrap(), "the player");
        assert_eq!(
            served.metadata().unwrap().permissions().mode() & 0o111,
            0o111
        );
        assert_eq!(
            player.metadata().unwrap().permissions().mode() & 0o111,
            0o111
        );
        let files = listed(&out);
        let shipped = data(Path::new(""), &name).join("project.toml");
        for file in [
            &program(&name),
            &server(&name),
            "src/server.rs",
            "Cargo.toml",
            "Cargo.lock",
            "src/main.rs",
            &shipped.to_string_lossy(),
        ] {
            assert!(files.iter().any(|f| f == file), "{file} in {files:?}");
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A rebuild that cargo fails takes the earlier player away, since it was linked for other
    /// data, and lists what it made, so that the next build replaces it.
    #[cfg(unix)]
    #[test]
    fn a_player_never_runs_beside_data_of_another_build() {
        let project = neutral("rebuild");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let name = crate_name(&loaded(&project).name);
        let built = scratch.join("elsewhere/player");
        std::fs::create_dir_all(built.parent().unwrap()).unwrap();
        std::fs::write(&built, "the old player").unwrap();
        let cargo = cargo_for(&scratch, &name, &built);
        assert_eq!(compiled(&project, &out, cargo).ok(), Some(DONE));
        add_document(&project, "new.yaml");

        let Err(Failure(code, said)) = compiled(&project, &out, fake_cargo(&scratch, "exit 101"))
        else {
            panic!("a failed cargo built");
        };
        assert_eq!(code, FAILED);
        assert!(said.starts_with("cargo couldn't build"), "{said}");
        assert!(!out.join(program(&name)).exists());
        let new = data(&out, &name).join("entities/new.yaml");
        assert!(new.exists());
        let listed_new = data(Path::new(""), &name).join("entities/new.yaml");
        assert!(listed(&out).contains(&listed_new.to_string_lossy().into_owned()));

        std::fs::remove_file(project.join("entities/new.yaml")).unwrap();
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!new.exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// Cargo may change the lock file and then fail: the list names the lock file as it is now,
    /// so that the next build replaces it rather than keep it as the user's.
    #[cfg(unix)]
    #[test]
    fn a_failed_compile_never_blocks_the_next_build() {
        let project = neutral("failed-compile");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        let cargo = fake_cargo(
            &scratch,
            &format!(
                "echo '# resolved' >> {}\nexit 101",
                quoted(&out.join("Cargo.lock"))
            ),
        );
        let Err(Failure(code, said)) = compiled(&project, &out, cargo) else {
            panic!("a failed cargo built");
        };
        assert_eq!(code, FAILED);
        assert!(said.starts_with("cargo couldn't build"), "{said}");
        let lock = std::fs::read_to_string(out.join("Cargo.lock")).unwrap();
        assert!(
            lock.ends_with("# resolved\n"),
            "cargo didn't write the lock file"
        );
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A file that `kepler build` didn't make stops a rebuild, which names it and touches
    /// nothing: at the top, in the data, a folder of someone else or a file at an unlisted name.
    #[test]
    fn a_users_file_is_kept_and_the_build_refuses() {
        let project = neutral("users-file");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let list = std::fs::read_to_string(out.join(LIST)).unwrap();
        let main = std::fs::read_to_string(out.join("src/main.rs")).unwrap();
        let in_data = data(Path::new(""), NAME).join("mine");
        let in_data = in_data.to_str().unwrap();
        for theirs in ["notes.txt", in_data, "docs/readme", "src/lib.rs"] {
            let path = out.join(theirs);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, "mine").unwrap();
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("built over {theirs}");
            };
            assert_eq!(code, FAILED);
            // A folder that holds no file of the build is named as a whole.
            let named = theirs.strip_suffix("/readme").unwrap_or(theirs);
            assert!(
                said.contains(named) && said.contains("didn't make"),
                "{said}"
            );
            assert!(said.contains("--out"), "{said}");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "mine");
            assert_eq!(std::fs::read_to_string(out.join(LIST)).unwrap(), list);
            assert_eq!(
                std::fs::read_to_string(out.join("src/main.rs")).unwrap(),
                main
            );
            assert!(data(&out, NAME).join("project.toml").is_file());
            std::fs::remove_file(&path).unwrap();
            if theirs.starts_with("docs") {
                std::fs::remove_dir(out.join("docs")).unwrap();
            }
        }
        // An empty folder is someone's too.
        std::fs::create_dir(out.join("empty")).unwrap();
        assert!(no_compile(&project, &out).is_err());
        assert!(out.join("empty").is_dir());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A file that `kepler build` made but that changed since stops a rebuild, which names it and
    /// touches nothing; a link in its place too.
    #[test]
    fn a_changed_build_file_is_kept_and_the_build_refuses() {
        let project = neutral("changed");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let list = std::fs::read_to_string(out.join(LIST)).unwrap();
        let in_data = data(Path::new(""), NAME).join("project.toml");
        let in_data = in_data.to_str().unwrap();
        for changed in ["src/main.rs", in_data, "Cargo.lock"] {
            let path = out.join(changed);
            let was = std::fs::read(&path).unwrap();
            std::fs::write(&path, "changed").unwrap();
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("built over a changed {changed}");
            };
            assert_eq!(code, FAILED);
            assert!(
                said.contains(changed) && said.contains("changed since"),
                "{said}"
            );
            assert_eq!(std::fs::read_to_string(&path).unwrap(), "changed");
            assert_eq!(std::fs::read_to_string(out.join(LIST)).unwrap(), list);
            std::fs::write(&path, was).unwrap();
        }
        #[cfg(unix)]
        {
            let theirs = scratch.join("theirs.rs");
            std::fs::write(&theirs, main_rs(&[], "project")).unwrap();
            std::fs::remove_file(out.join("src/main.rs")).unwrap();
            std::os::unix::fs::symlink(&theirs, out.join("src/main.rs")).unwrap();
            let Err(Failure(_, said)) = no_compile(&project, &out) else {
                panic!("built over a link");
            };
            assert!(said.contains("changed since"), "{said}");
            assert!(theirs.is_file());
            assert!(out.join("src/main.rs").is_symlink());
        }
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// An earlier build, as it was made, is replaced: a file the project no longer has goes, and
    /// cargo's build folder stays.
    #[test]
    fn an_unchanged_build_is_replaced() {
        let project = neutral("unchanged");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        add_document(&project, "old.yaml");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(data(&out, NAME).join("entities/old.yaml").is_file());
        std::fs::create_dir_all(out.join(CARGO_TARGET).join("release")).unwrap();
        std::fs::write(out.join(CARGO_TARGET).join("release/cache"), "cargo's").unwrap();

        std::fs::remove_file(project.join("entities/old.yaml")).unwrap();
        add_document(&project, "new.yaml");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!data(&out, NAME).join("entities/old.yaml").exists());
        assert!(data(&out, NAME).join("entities/new.yaml").is_file());
        assert!(out.join(CARGO_TARGET).join("release/cache").is_file());
        let files = listed(&out);
        assert!(!files.iter().any(|f| f.contains("old.yaml")), "{files:?}");
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// A list that `kepler build` didn't write stops the build, and no file it names is removed.
    #[test]
    fn a_list_of_someone_else_is_refused() {
        let project = neutral("their-list");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        std::fs::create_dir_all(&out).unwrap();
        std::fs::write(out.join("license"), "theirs").unwrap();
        let hash = sha256(&out.join("license")).unwrap();
        for text in [
            "license".to_owned(),
            format!("{hash}  license\n"),
            format!("{LISTED}\n{hash}  ../license\n"),
            format!("{LISTED}\n{hash}  target/license\n"),
            format!("{LISTED}\nlicense\n"),
        ] {
            std::fs::write(out.join(LIST), &text).unwrap();
            let Err(Failure(code, said)) = no_compile(&project, &out) else {
                panic!("built with the list {text:?}");
            };
            assert_eq!(code, FAILED);
            assert!(
                said.contains("not a list") && said.contains("--out"),
                "{said}"
            );
            assert!(out.join("license").is_file());
            assert!(!out.join("Cargo.toml").exists());
        }
        assert_eq!(
            parse_list(&format!("{LISTED}\n{hash}  license\n")).map(|l| l.len()),
            Some(1)
        );
        std::fs::remove_dir_all(&scratch).unwrap();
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
                cook: Some(Cooking::Free),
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
        assert!(out.join(program("drift-field")).is_file());

        rename("drift-field", "Alpha");
        assert_eq!(compiled("alpha"), Some(DONE));
        assert!(!out.join(program("drift-field")).exists());
        assert!(out.join(program("alpha")).is_file());

        rename("Alpha", "Beta");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert!(!out.join(program("alpha")).exists());
        assert!(!out.join(program("beta")).exists());
        assert!(!listed(&out).contains(&program("alpha")));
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
            cook: Some(Cooking::Free),
            ..Options::default()
        })
    }

    /// A build whose data folder would be the project itself stops before it writes.
    #[test]
    fn the_project_is_never_replaced() {
        let game = neutral("itself");
        let scratch = game.parent().unwrap().to_owned();
        let project = scratch.join("project");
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
        std::fs::create_dir_all(other.join("project")).unwrap();
        std::fs::write(other.join("Cargo.toml"), "[package]\nname = \"mine\"\n").unwrap();
        std::fs::write(other.join("project/notes"), "mine").unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &other) else {
            panic!("built over another crate");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("didn't make"), "{said}");
        assert_eq!(
            std::fs::read_to_string(other.join("Cargo.toml")).unwrap(),
            "[package]\nname = \"mine\"\n"
        );
        assert!(other.join("project/notes").is_file());
        assert!(!other.join("src").exists());

        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// `--out` is judged where the writes land: `a/missing/..` is `a`, with its own files.
    #[test]
    fn a_missing_folder_then_dot_dot_is_judged_as_its_parent() {
        let project = neutral("dotdot");
        let scratch = project.parent().unwrap().to_owned();
        let other = scratch.join("workspace");
        std::fs::create_dir_all(other.join("project")).unwrap();
        std::fs::write(other.join("Cargo.toml"), "[package]\nname = \"mine\"\n").unwrap();
        std::fs::write(other.join("project/notes"), "mine").unwrap();
        let Err(Failure(code, said)) = no_compile(&project, &other.join("missing/..")) else {
            panic!("built over another crate");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("didn't make"), "{said}");
        assert_eq!(
            std::fs::read_to_string(other.join("Cargo.toml")).unwrap(),
            "[package]\nname = \"mine\"\n"
        );
        assert!(other.join("project/notes").is_file());
        assert!(!other.join("missing").exists());
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// `--no-compile` writes the crate and the project's data, without its build folders and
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
            cook: Some(Cooking::Free),
            ..Options::default()
        };
        assert_eq!(build(options).ok(), Some(DONE));
        assert!(out.join("Cargo.toml").is_file());
        assert!(out.join("Cargo.lock").is_file());
        assert!(out.join("src/main.rs").is_file());
        let data = data(&out, NAME);
        assert!(data.join("project.toml").is_file());
        assert!(data.join("blocks/drift/block.toml").is_file());
        assert!(!data.join("target").exists());
        assert!(!data.join("out").exists());
        loaded(&data);
        std::fs::remove_dir_all(project.parent().unwrap()).unwrap();
    }

    /// Twice, as a rebuild replaces what it made. The hidden and the unnamed files stay home.
    #[test]
    fn a_web_build_writes_the_list_and_its_files() {
        let scratch = std::env::temp_dir().join(format!("kepler-build-web-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&scratch);
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/still");
        for _ in 0..2 {
            let options = Options {
                project: Some(project.clone()),
                out: Some(scratch.join("out")),
                web: true,
                ..Options::default()
            };
            assert_eq!(build(options).ok(), Some(DONE));
        }
        let text = std::fs::read_to_string(scratch.join("out/project.json")).unwrap();
        let listed: Vec<String> = serde_json::from_str(&text).unwrap();
        assert!(listed.contains(&"project.toml".to_owned()), "{text}");
        for file in &listed {
            let made = std::fs::read(scratch.join("out/project").join(file)).unwrap();
            assert_eq!(made, std::fs::read(project.join(file)).unwrap(), "{file}");
        }
        std::fs::remove_dir_all(&scratch).unwrap();
        let mut both = Parser::from_iter(["build", "p", "--web", "--no-compile"]);
        assert!(parse(&mut both).is_err());
    }

    /// `--target` picks a row of the table: one of no row is a wrong argument, a native one of
    /// another system and a later one can't be built, and each says why before anything is
    /// written.
    #[test]
    fn the_target_picks_the_package() {
        let project = engine_path(RUNTIME);
        let scratch =
            std::env::temp_dir().join(format!("kepler-build-target-{}", std::process::id()));
        let out = scratch.join("out");
        let built = |target: &str| {
            let mut args = Parser::from_iter(["build", "p", "--target", target, "--no-compile"]);
            let mut options = parse(&mut args).unwrap();
            options.project = Some(project.clone());
            options.out = Some(out.clone());
            options.cook = Some(Cooking::Free);
            build(options)
        };
        let Err(Failure(code, said)) = built("dos") else {
            panic!("built for dos");
        };
        assert_eq!(code, crate::play::USED_WRONG);
        assert!(said.contains("choose one of linux"), "{said}");
        for target in ["ios", "android"] {
            let Err(Failure(code, said)) = built(target) else {
                panic!("built for {target}");
            };
            assert_eq!(code, FAILED);
            assert!(said.contains("doesn't make it yet"), "{said}");
        }
        let (here, _) = native_here();
        let other = ["linux", "windows", "macos"]
            .into_iter()
            .find(|t| *t != here)
            .unwrap();
        let Err(Failure(code, said)) = built(other) else {
            panic!("built for {other}");
        };
        assert_eq!(code, FAILED);
        assert!(said.contains("builds only on"), "{said}");
        assert!(!out.exists());

        let mut both = Parser::from_iter(["build", "p", "--web", "--target", here]);
        assert!(parse(&mut both).is_err());
        let mut same = Parser::from_iter(["build", "p", "--web", "--target", "web"]);
        assert_eq!(parse(&mut same).unwrap().target.as_deref(), Some("web"));
    }

    /// The platform's own files go in the package, with the project's names in them.
    #[test]
    fn the_package_has_its_platforms_files() {
        let project = neutral("platform");
        let scratch = project.parent().unwrap().to_owned();
        let out = scratch.join("out");
        assert_eq!(no_compile(&project, &out).ok(), Some(DONE));
        let (target, native) = native_here();
        for (path, text) in package::files(native, NAME, NAME) {
            let made = std::fs::read_to_string(out.join(target).join(&path)).unwrap();
            assert_eq!(made, text, "{path}");
        }
        let main = std::fs::read_to_string(out.join("src/main.rs")).unwrap();
        let from = |program: &str, to: &str| {
            let path = package::data_from_program(program, to);
            package::filled(&path, NAME, NAME, false)
        };
        let data = from(native.program, native.data);
        assert!(
            main.contains(&format!("run_native(NATIVES, {data:?})")),
            "{main}"
        );
        let server = std::fs::read_to_string(out.join("src/server.rs")).unwrap();
        let data = from(native.server, native.data);
        let player = from(native.server, native.program);
        assert!(
            server.contains(&format!("serve_native(NATIVES, {data:?}, {player:?})")),
            "{server}"
        );
        std::fs::remove_dir_all(&scratch).unwrap();
    }

    /// The files of a macOS bundle are written on any system, where the row says.
    #[test]
    fn a_bundles_files_go_in_the_bundle() {
        let Kind::Native(macos) = &package::format("macos").unwrap().kind else {
            panic!("macos isn't native");
        };
        let out = std::env::temp_dir().join(format!("kepler-build-bundle-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&out);
        let mut made = vec![];
        let files = package::files(macos, "my_game", "My Game");
        write_files(&out, "macos", &files, &mut made).unwrap();
        assert_eq!(made, ["macos/my_game.app/Contents/Info.plist"]);
        let text = std::fs::read_to_string(out.join(&made[0])).unwrap();
        assert!(text.contains("kepler.game.my-game"), "{text}");
        std::fs::remove_dir_all(&out).unwrap();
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
