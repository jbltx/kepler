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

pub fn run(mut args: Parser) -> ExitCode {
    exit(parse(&mut args).and_then(build), "build")
}

#[derive(Debug, Default)]
struct Options {
    help: bool,
    project: Option<PathBuf>,
    out: Option<PathBuf>,
    no_compile: bool,
}

fn parse(args: &mut Parser) -> Result<Options, Failure> {
    let mut options = Options::default();
    while let Some(arg) = args.next()? {
        match arg {
            Arg::Long("help") | Arg::Short('h') => options.help = true,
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
    let Some(folder) = options.project else {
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
    let blocks = linked(&folder, &project).map_err(failed)?;
    write_crate(&out, &name, &blocks).map_err(failed)?;
    copy_data(&folder, &out.join(DATA), &out).map_err(failed)?;
    if options.no_compile {
        println!("wrote {}", out.display());
        return Ok(DONE);
    }
    let player = compile(&out, &name).map_err(failed)?;
    println!("built {}", player.display());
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
        blocks.push(Linked {
            block: block.name.clone(),
            package,
            path,
        });
    }
    Ok(blocks)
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
    if name.is_empty() || name.starts_with(|c: char| c.is_ascii_digit()) {
        format!("project-{name}")
    } else {
        name.to_owned()
    }
}

/// The folder of this engine, which the generated crate links.
fn engine() -> Result<PathBuf, String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    std::fs::canonicalize(&root).map_err(|e| format!("the engine at {}: {e}", root.display()))
}

/// A path in a TOML string.
fn quoted(path: &Path) -> String {
    format!("{:?}", path.to_string_lossy())
}

/// The Cargo.toml of the generated crate.
fn manifest(name: &str, engine: &Path, blocks: &[Linked]) -> String {
    let mut text = format!(
        "# Made by `kepler build`. It links the engine's player and the systems of the project's \
         blocks:\n# run `kepler build` again rather than change it.\n\n\
         [package]\nname = \"{name}\"\nversion = \"0.0.0\"\nedition = \"2024\"\npublish = false\n\n\
         [dependencies]\nkepler-player = {{ path = {} }}\n",
        quoted(&engine.join("apps/player"))
    );
    for block in blocks {
        let _ = writeln!(
            text,
            "{} = {{ path = {} }}",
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
        let _ = writeln!(
            text,
            "    ({:?}, {}::SCRIPT),",
            block.block,
            block.package.replace('-', "_")
        );
    }
    text.push_str(
        "];\n\nfn main() -> std::process::ExitCode {\n    kepler_player::run_native(NATIVES)\n}\n",
    );
    text
}

fn write_crate(out: &Path, name: &str, blocks: &[Linked]) -> Result<(), String> {
    let write = |path: PathBuf, text: &str| {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))
    };
    let engine = engine()?;
    write(out.join("Cargo.toml"), &manifest(name, &engine, blocks))?;
    write(out.join("src/main.rs"), &main_rs(blocks))?;
    // The engine's versions of its dependencies, which its gates checked.
    let lock = out.join("Cargo.lock");
    if !lock.exists() {
        std::fs::copy(engine.join("Cargo.lock"), &lock)
            .map_err(|e| format!("{}: {e}", lock.display()))?;
    }
    Ok(())
}

/// Copies the project in `from` to `to`, without build folders, hidden files and `skip`.
fn copy_data(from: &Path, to: &Path, skip: &Path) -> Result<(), String> {
    let skip = std::fs::canonicalize(skip).map_err(|e| format!("{}: {e}", skip.display()))?;
    if to.exists() {
        std::fs::remove_dir_all(to).map_err(|e| format!("{}: {e}", to.display()))?;
    }
    copy_all(from, to, &skip)
}

fn copy_all(from: &Path, to: &Path, skip: &Path) -> Result<(), String> {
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
        if kind.is_dir() {
            if std::fs::canonicalize(&path).is_ok_and(|p| p == skip) {
                continue;
            }
            copy_all(&path, &to.join(&name), skip)?;
        } else {
            std::fs::copy(&path, to.join(&name)).map_err(|e| failed(&path, e))?;
        }
    }
    Ok(())
}

/// Compiles the crate in `out` for release, and puts the player beside the project's data.
fn compile(out: &Path, name: &str) -> Result<PathBuf, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(["build", "--release", "--manifest-path"])
        .arg(out.join("Cargo.toml"))
        .status()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if !status.success() {
        return Err(format!("cargo couldn't build {}", out.display()));
    }
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| out.join("target"), PathBuf::from);
    let program = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let built = target.join("release").join(&program);
    let player = out.join(&program);
    std::fs::copy(&built, &player).map_err(|e| format!("{}: {e}", built.display()))?;
    Ok(player)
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
        let project = scratch.join("game");
        copy_all(&engine_path(RUNTIME), &project, Path::new("/nowhere")).unwrap();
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
            }]
        );
        let main = main_rs(&blocks);
        assert!(
            main.contains("(\"drift\", kepler_runtime_test_drift::SCRIPT),"),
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
        assert_eq!(keys, ["kepler-player", "kepler-runtime-test-drift"]);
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
