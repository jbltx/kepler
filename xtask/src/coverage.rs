//! Line coverage per crate. It may not drop below `main`'s.
//!
//! The tests run once, with coverage, in a build folder of their own. This program wraps rustc
//! there and gives coverage only to our crates, built for this machine: dependencies would only
//! run slower, and some tests build wasm with cargo themselves, where coverage has no runtime.
//! `llvm-profdata` and `llvm-cov` come from the toolchain's `llvm-tools`. They read only the
//! binaries of this build, so old ones in the folder don't count.
//!
//! CI's machine has no graphics card and no sound card, so tests that draw or play skip there, and
//! their lines count as missed. `--like-ci` hides both from the tests, so that a drop shows before
//! a push.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    time::Instant,
};

use serde_json::Value;

use crate::{
    Result,
    baselines::{Better, Gate, Tolerance, Values},
    run::{command, output, show_command, target},
    tools::wasi_sdk,
};

pub const GATE: Gate = Gate {
    name: "coverage",
    what: "line coverage",
    unit: "%",
    better: Better::Higher,
    // Tests with threads don't always take the same lines.
    tolerance: Tolerance::Points(0.5),
    decimals: 2,
};

/// Crates whose coverage isn't a gate. The tests of `xtask` take other paths with the load of
/// the machine and the state of git: two runs in a row gave 57 % and 74 %.
const SKIP: [&str; 1] = ["xtask"];

/// Set while this program wraps rustc: the crates that get coverage.
const WRAP: &str = "KEPLER_COVERAGE_CRATES";
const HOST: &str = "KEPLER_COVERAGE_HOST";

/// Runs rustc, with coverage for our crates, if cargo started this program in its place.
pub fn wrap_rustc() -> Option<std::process::ExitCode> {
    let ours = std::env::var(WRAP).ok()?;
    let mut args = std::env::args_os().skip(1);
    let rustc = args.next()?;
    // The tests of this program run it too, with the same variables.
    if Path::new(&rustc).file_stem()? != "rustc" {
        return None;
    }
    let args: Vec<_> = args.collect();
    let value = |flag: &str| {
        let at = args.iter().position(|a| a == flag)?;
        args.get(at + 1)?.to_str()
    };
    let host = std::env::var(HOST).ok();
    let ours = value("--crate-name").is_some_and(|name| ours.split(',').any(|o| o == name))
        && value("--target").is_none_or(|t| Some(t) == host.as_deref());
    let mut rustc = std::process::Command::new(rustc);
    rustc.args(&args);
    if ours {
        rustc.args(["-C", "instrument-coverage", "--cfg", "coverage"]);
    }
    let code = match rustc.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(e) => {
            eprintln!("can't run rustc: {e}");
            1
        }
    };
    Some(std::process::ExitCode::from(
        u8::try_from(code).unwrap_or(1),
    ))
}

/// How many test programs run at once. Many of them mostly wait, or have one long test. So two keep
/// the two cores of CI's machine busy. More would break tests that expect answers in time.
const AT_ONCE: usize = 2;

/// The host, such as `aarch64-apple-darwin`, and the folder of its LLVM tools.
fn host() -> Result<(String, PathBuf)> {
    let about = output("rustc", &["-vV"])?;
    let host = about
        .lines()
        .find_map(|line| line.strip_prefix("host: "))
        .ok_or("rustc doesn't name its host")?
        .to_owned();
    let sysroot = output("rustc", &["--print", "sysroot"])?;
    let tools = Path::new(&sysroot)
        .join("lib/rustlib")
        .join(&host)
        .join("bin");
    Ok((host, tools))
}

/// No file is there: a driver list that lists nothing.
const NOWHERE: &str = "/nonexistent/kepler-like-ci";

/// What hides CI's missing devices from a program on Linux. wgpu reaches the graphics card only
/// through Vulkan here: its GL isn't built.
const LIKE_CI: [(&str, &str); 4] = [
    // The Vulkan loader reads no other driver list. The old name, then the new one.
    ("VK_ICD_FILENAMES", NOWHERE),
    ("VK_DRIVER_FILES", NOWHERE),
    // ALSA, which cpal plays through on Linux, then knows no device `default`.
    ("ALSA_CONFIG_PATH", "/dev/null"),
    // As GitHub sets it.
    ("CI", "true"),
];

/// It would add a driver to the empty list.
const ADDS_A_DRIVER: &str = "VK_ADD_DRIVER_FILES";

/// Makes a program see no graphics card and no sound card, as on CI's machine.
fn like_ci(command: &mut Command) {
    command.envs(LIKE_CI).env_remove(ADDS_A_DRIVER);
}

/// Runs the tests with coverage, then checks it against the baseline.
pub fn tests() -> Result {
    measure(false)
}

/// The same, without a graphics card or a sound card, as CI measures it.
pub fn tests_like_ci() -> Result {
    if !cfg!(target_os = "linux") {
        println!(
            "Only Linux can hide the graphics card and the sound card from the tests. Here they \
             still draw and play, so a drop in a crate that needs them may show only in CI."
        );
    }
    measure(true)
}

fn measure(hide_devices: bool) -> Result {
    let (host, tools) = host()?;
    let tool = |name: &str| tools.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    if !tool("llvm-cov").exists() {
        return Err("no llvm-cov: rustup component add llvm-tools".into());
    }
    let folder = target()?.join("llvm-cov-target");
    let profiles = Profiles::new(&folder, std::process::id())?;
    let this = std::env::current_exe().map_err(|e| e.to_string())?;
    // A test builds the runtime, with its C++, for a browser.
    let wasi_sdk = wasi_sdk()?;
    let crates = crates()?;
    let ours: Vec<&str> = crates
        .iter()
        .flat_map(|c| c.targets.iter().map(String::as_str))
        .collect();
    let with_coverage = |program: &str, args: &[&str]| {
        let mut command = command(program, args);
        command
            .env("CARGO_TARGET_DIR", &folder)
            .env("RUSTC_WRAPPER", &this)
            .env(WRAP, ours.join(","))
            .env(HOST, &host)
            .env("WASI_SDK_PATH", &wasi_sdk)
            .env(
                "LLVM_PROFILE_FILE",
                profiles.folder.join("kepler-%p-%10m.profraw"),
            );
        if hide_devices {
            like_ci(&mut command);
        }
        command
    };
    let cargo = |args: &[&str]| with_coverage("cargo", args);
    let start = Instant::now();
    let build = cargo(&[
        "test",
        "--workspace",
        "--locked",
        "--no-run",
        "--message-format=json-render-diagnostics",
    ])
    .stderr(Stdio::inherit())
    .output()
    .map_err(|e| format!("can't build the tests: {e}"))?;
    let built = String::from_utf8_lossy(&build.stdout);
    let binaries = built_executables(build.status.success(), &built)?;
    println!("{:.1} s to build the tests", start.elapsed().as_secs_f64());

    run_all(&test_programs(&built), |test| {
        // As cargo runs it.
        let mut run = with_coverage(&test.program, &["--quiet"]);
        run.current_dir(&test.folder)
            .env("CARGO_MANIFEST_DIR", &test.folder);
        run
    })?;
    show_command(&mut cargo(&[
        "test",
        "--workspace",
        "--locked",
        "--quiet",
        "--doc",
    ]))?;

    let list = profiles.files()?;
    let data = profiles.folder.join("kepler.profdata");
    let profiles = profiles.folder.join("profiles.txt");
    std::fs::write(&profiles, list.join("\n")).map_err(|e| e.to_string())?;
    let mut merge = command(
        &tool("llvm-profdata").display().to_string(),
        &["merge", "-sparse"],
    );
    merge
        .arg(format!("--input-files={}", profiles.display()))
        .arg("-o")
        .arg(&data);
    show_command(&mut merge)?;

    let mut export = command(
        &tool("llvm-cov").display().to_string(),
        // Lines, not summaries: two crates that compile one file may cover different lines of it.
        &["export", "-format=lcov"],
    );
    export.arg(format!("-instr-profile={}", data.display()));
    for binary in &binaries {
        export.arg("-object").arg(binary);
    }
    let out = export
        .output()
        .map_err(|e| format!("can't run llvm-cov: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "llvm-cov failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    let now = per_crate(&String::from_utf8_lossy(&out.stdout), &crates)?;
    println!("line coverage:");
    for (name, percent) in &now {
        println!("{percent:>7.2} %  {name}");
    }
    GATE.check(&now)
}

/// The coverage profiles of one run. Runs that share a build folder, such as two
/// `cargo xtask update` at once, would otherwise delete or mix each other's.
struct Profiles {
    folder: PathBuf,
}

impl Profiles {
    fn new(build: &Path, run: u32) -> Result<Self> {
        let folder = build.join(format!("profiles-{run}"));
        // Left by a stopped run whose process had the same id.
        match std::fs::remove_dir_all(&folder) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(format!("{}: {e}", folder.display()));
            }
            _ => {}
        }
        std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        Ok(Self { folder })
    }

    fn files(&self) -> Result<Vec<String>> {
        let folder = &self.folder;
        let entries =
            std::fs::read_dir(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let mut list: Vec<String> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "profraw"))
            .map(|p| p.display().to_string())
            .collect();
        if list.is_empty() {
            return Err("the tests left no coverage profiles".into());
        }
        list.sort();
        Ok(list)
    }
}

impl Drop for Profiles {
    fn drop(&mut self) {
        // Each run leaves gigabytes of them.
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

/// The executables of a `cargo test --no-run`. A failed build lists only some of them, and its
/// coverage would be partial.
fn built_executables(success: bool, messages: &str) -> Result<Vec<String>> {
    if !success {
        return Err("the tests don't build".into());
    }
    Ok(artifacts(messages)
        .filter_map(|m| m["executable"].as_str().map(str::to_owned))
        .collect())
}

/// What cargo built, from its JSON messages: test programs, and the programs that tests start.
fn artifacts(messages: &str) -> impl Iterator<Item = Value> {
    messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact")
}

#[derive(Debug, PartialEq)]
struct TestProgram {
    /// The crate's folder and the test's name.
    name: String,
    program: String,
    /// Where cargo runs it.
    folder: PathBuf,
}

fn test_programs(messages: &str) -> Vec<TestProgram> {
    artifacts(messages)
        .filter(|m| m["profile"]["test"] == true)
        .filter_map(|m| {
            let folder = Path::new(m["manifest_path"].as_str()?).parent()?;
            let owner = folder.file_name()?.display();
            Some(TestProgram {
                name: format!("{owner}/{}", m["target"]["name"].as_str()?),
                program: m["executable"].as_str()?.to_owned(),
                folder: folder.to_owned(),
            })
        })
        .collect()
}

/// Runs all test programs, a few at once, and shows what each one printed when it ends. Runs the
/// rest too if one fails.
fn run_all(tests: &[TestProgram], start: impl Fn(&TestProgram) -> Command + Sync) -> Result {
    if tests.is_empty() {
        return Err("cargo built no tests".into());
    }
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|scope| {
        for _ in 0..AT_ONCE {
            scope.spawn(|| {
                while let Some(test) = tests.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let since = Instant::now();
                    let out = start(test).output();
                    let seconds = since.elapsed().as_secs_f64();
                    let (passed, text) = match out {
                        Ok(out) => {
                            let both = [out.stdout, out.stderr].concat();
                            (
                                out.status.success(),
                                String::from_utf8_lossy(&both).into_owned(),
                            )
                        }
                        Err(e) => (false, e.to_string()),
                    };
                    // One call, so that two programs don't mix their lines.
                    println!("{seconds:>7.1} s  {}\n{}", test.name, text.trim());
                    if !passed {
                        let mut failed = failed.lock().unwrap_or_else(PoisonError::into_inner);
                        failed.push(test.name.as_str());
                    }
                }
            });
        }
    });
    let failed = failed.into_inner().unwrap_or_else(PoisonError::into_inner);
    if failed.is_empty() {
        return Ok(());
    }
    Err(format!("these tests failed: {}", failed.join(", ")))
}

struct Crate {
    name: String,
    folder: String,
    /// The names of its libraries, binaries and tests, as rustc knows them.
    targets: Vec<String>,
}

fn crates() -> Result<Vec<Crate>> {
    let text = output(
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1", "--locked"],
    )?;
    let value: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let packages = value["packages"].as_array().ok_or("no packages")?;
    Ok(packages
        .iter()
        .filter_map(|p| {
            let manifest = p["manifest_path"].as_str()?;
            let targets = p["targets"].as_array()?.iter();
            Some(Crate {
                name: p["name"].as_str()?.to_owned(),
                folder: manifest.strip_suffix("Cargo.toml")?.to_owned(),
                targets: targets
                    .filter_map(|t| Some(t["name"].as_str()?.replace('-', "_")))
                    .collect(),
            })
        })
        .collect())
}

/// The path without `.` and `..`, resolved by name only. A `#[path]` module of one crate names a
/// file of another one as `gates/scenes/src/../../../crates/...`, and it belongs to the second.
fn lexical(path: &str) -> PathBuf {
    let mut clean = PathBuf::new();
    for part in Path::new(path).components() {
        match part {
            Component::CurDir => {}
            // Above the root is the root.
            Component::ParentDir => match clean.components().next_back() {
                Some(Component::Normal(_)) => {
                    clean.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => clean.push(part),
            },
            _ => clean.push(part),
        }
    }
    clean
}

/// Line coverage in percent, per crate, from the LCOV of `llvm-cov export`. A file belongs to the
/// crate with the longest folder around it: crates can hold other crates. A file that two crates
/// compile, through `#[path]`, counts once, for the crate whose folder holds it.
fn per_crate(report: &str, crates: &[Crate]) -> Result<Values> {
    let folders: Vec<(PathBuf, &Crate)> = crates.iter().map(|c| (lexical(&c.folder), c)).collect();
    // One entry per real file. llvm-cov merges a file only under one spelling of its path, so a
    // line counts as covered if the tests of any spelling reached it.
    let mut reached: BTreeMap<PathBuf, BTreeMap<u64, bool>> = BTreeMap::new();
    let mut file = None;
    for line in report.lines() {
        if let Some(name) = line.strip_prefix("SF:") {
            file = Some(reached.entry(lexical(name)).or_default());
        } else if let Some(data) = line.strip_prefix("DA:") {
            let mut fields = data.split(',');
            let number = |field: Option<&str>| {
                field
                    .and_then(|f| f.trim().parse::<u64>().ok())
                    .ok_or_else(|| format!("bad line in the coverage report: {line}"))
            };
            let at = number(fields.next())?;
            let hits = number(fields.next())?;
            let lines = file
                .as_mut()
                .ok_or_else(|| format!("a line before any file in the coverage report: {line}"))?;
            *lines.entry(at).or_default() |= hits > 0;
        } else if line == "end_of_record" {
            file = None;
        }
    }
    if reached.is_empty() {
        return Err("no files in the coverage report".into());
    }
    let unique = reached.into_iter().map(|(path, lines)| {
        let covered = lines.values().filter(|&&hit| hit).count() as u64;
        (path, (covered, lines.len() as u64))
    });
    let mut lines: BTreeMap<&str, (u64, u64)> = BTreeMap::new();
    for (path, (covered, count)) in unique {
        let Some((folder, owner)) = folders
            .iter()
            .filter(|(folder, _)| path.starts_with(folder))
            .max_by_key(|(folder, _)| folder.components().count())
        else {
            continue;
        };
        // Tests cover themselves. Only the code that they test counts. A build script runs only
        // while cargo builds, where coverage never sees it, even when a test includes it.
        let inner = path.strip_prefix(folder).unwrap_or(&path);
        if ["tests", "benches", "examples", "build.rs"]
            .iter()
            .any(|d| inner.starts_with(d))
        {
            continue;
        }
        let entry = lines.entry(owner.name.as_str()).or_default();
        entry.0 += covered;
        entry.1 += count;
    }
    Ok(lines
        .into_iter()
        .filter(|(name, (_, count))| *count > 0 && !SKIP.contains(name))
        .map(|(name, (covered, count))| (name.to_owned(), 100.0 * covered as f64 / count as f64))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file in LCOV whose first `covered` of `count` lines ran.
    fn file(name: &str, covered: u64, count: u64) -> String {
        lines(
            name,
            &(1..=count)
                .map(|n| (n, u64::from(n <= covered)))
                .collect::<Vec<_>>(),
        )
    }

    /// A file in LCOV, with the hits of each line.
    fn lines(name: &str, hits: &[(u64, u64)]) -> String {
        let data: String = hits.iter().map(|(n, h)| format!("DA:{n},{h}\n")).collect();
        format!("SF:{name}\n{data}LF:{}\nend_of_record\n", hits.len())
    }

    #[test]
    fn a_file_that_two_crates_compile_joins_the_lines_that_each_covers() {
        let crates = [
            ("kepler-scenes", "/w/gates/scenes/"),
            ("kepler-spatial", "/w/crates/sim/spatial/"),
        ]
        .map(|(name, folder)| Crate {
            name: name.into(),
            folder: folder.into(),
            targets: vec![],
        });
        // Each crate's tests cover a different half of the file.
        let report = [
            lines(
                "/w/gates/scenes/src/../../../crates/sim/spatial/src/shared.rs",
                &[(1, 3), (2, 1), (3, 0), (4, 0)],
            ),
            lines(
                "/w/crates/sim/spatial/src/shared.rs",
                &[(1, 0), (2, 0), (3, 7), (4, 2)],
            ),
            file("/w/gates/scenes/src/lib.rs", 1, 1),
        ]
        .concat();
        let now = per_crate(&report, &crates).unwrap();
        let expected: Values = [
            ("kepler-scenes".to_owned(), 100.0),
            ("kepler-spatial".to_owned(), 100.0),
        ]
        .into();
        assert_eq!(now, expected);
    }

    #[test]
    fn a_broken_coverage_report_is_an_error() {
        assert!(per_crate("", &[]).is_err());
        assert!(per_crate("DA:1,1\n", &[]).is_err());
        assert!(per_crate("SF:/w/a.rs\nDA:x,1\n", &[]).is_err());
    }

    #[test]
    fn files_count_for_the_innermost_crate() {
        let crates = [
            ("sdk", "/w/sdk/"),
            ("combat", "/w/sdk/examples/combat/"),
            ("empty", "/w/empty/"),
            ("xtask", "/w/xtask/"),
        ]
        .map(|(name, folder)| Crate {
            name: name.into(),
            folder: folder.into(),
            targets: vec![],
        });
        let report = [
            file("/w/sdk/src/lib.rs", 3, 4),
            file("/w/sdk/src/more.rs", 1, 4),
            file("/w/sdk/examples/combat/src/lib.rs", 1, 2),
            file("/w/sdk/tests/scripts.rs", 10, 10),
            file("/w/xtask/src/main.rs", 1, 2),
            file("/elsewhere/dep.rs", 0, 10),
        ]
        .concat();
        let now = per_crate(&report, &crates).unwrap();
        let expected: Values = [("combat".to_owned(), 50.0), ("sdk".to_owned(), 50.0)].into();
        assert_eq!(now, expected);
    }

    #[test]
    fn a_file_counts_for_the_crate_whose_folder_holds_it() {
        let crates = [
            ("kepler-scenes", "/w/gates/scenes/"),
            ("kepler-spatial", "/w/crates/sim/spatial/"),
            ("kepler-sample", "/w/games/sample/"),
        ]
        .map(|(name, folder)| Crate {
            name: name.into(),
            folder: folder.into(),
            targets: vec![],
        });
        let report = [
            file("/w/gates/scenes/src/lib.rs", 9, 10),
            // Scenes compiles both examples with `#[path]`.
            file(
                "/w/gates/scenes/src/../../../crates/sim/spatial/examples/region_digest.rs",
                0,
                30,
            ),
            file(
                "/w/gates/scenes/src/../../../games/sample/examples/sample_digest.rs",
                1,
                20,
            ),
            file("/w/crates/sim/spatial/src/./grid.rs", 3, 4),
            // The same file, once through scenes and once in its own crate.
            file(
                "/w/gates/scenes/src/../../../crates/sim/spatial/src/shared.rs",
                1,
                4,
            ),
            file("/w/crates/sim/spatial/src/shared.rs", 4, 4),
            file("/w/games/sample/src/lib.rs", 1, 2),
            // The sample's tests include its build script, whose `main` only cargo runs.
            file("/w/games/sample/tests/../build.rs", 5, 20),
            // A folder whose name only starts like a crate's.
            file("/w/games/sample-old/src/lib.rs", 0, 50),
        ]
        .concat();
        let now = per_crate(&report, &crates).unwrap();
        let expected: Values = [
            ("kepler-sample".to_owned(), 50.0),
            ("kepler-scenes".to_owned(), 90.0),
            ("kepler-spatial".to_owned(), 87.5),
        ]
        .into();
        assert_eq!(now, expected);
        assert_eq!(lexical("/a/b/../../../c"), PathBuf::from("/c"));
        assert_eq!(lexical("a/../../c"), PathBuf::from("../c"));
    }

    #[test]
    fn runs_the_tests_that_cargo_built() {
        let built = |name: &str, test: bool, executable: Value| {
            serde_json::json!({
                "reason": "compiler-artifact",
                "manifest_path": "/w/crates/hub/Cargo.toml",
                "target": { "name": name },
                "profile": { "test": test },
                "executable": executable,
            })
        };
        let messages = [
            built("hub", false, Value::Null),
            built("program", false, "/t/program".into()),
            built("crash", true, "/t/crash-1".into()),
            serde_json::json!({ "reason": "build-finished", "success": true }),
        ]
        .map(|m| m.to_string())
        .join("\n");
        // Coverage needs the programs that tests start, too.
        assert_eq!(
            built_executables(true, &messages).unwrap(),
            ["/t/program", "/t/crash-1"]
        );
        assert!(built_executables(false, &messages).is_err());
        assert_eq!(
            test_programs(&messages),
            [TestProgram {
                name: "hub/crash".into(),
                program: "/t/crash-1".into(),
                folder: "/w/crates/hub".into(),
            }]
        );
    }

    /// A test that asks for the graphics card or the sound card gets no answer, as on CI.
    #[cfg(target_os = "linux")]
    #[test]
    fn like_ci_hides_the_graphics_card_and_the_sound_card() {
        let mut shell = command(
            "sh",
            &[
                "-c",
                "echo \"$VK_ICD_FILENAMES|$VK_DRIVER_FILES|$ALSA_CONFIG_PATH|$CI|${VK_ADD_DRIVER_FILES-unset}\"",
            ],
        );
        shell.env(
            "VK_ADD_DRIVER_FILES",
            "/usr/share/vulkan/icd.d/lvp_icd.json",
        );
        like_ci(&mut shell);
        let out = shell.output().unwrap();
        let seen = String::from_utf8_lossy(&out.stdout);
        let [vulkan, driver, alsa, ci, added] = seen.trim().split('|').collect::<Vec<_>>()[..]
        else {
            panic!("{seen}");
        };
        assert!(
            !Path::new(vulkan).exists() && !Path::new(driver).exists(),
            "{seen}"
        );
        assert_eq!((alsa, ci, added), ("/dev/null", "true", "unset"));
    }

    /// Two updates at once share a build folder. Neither deletes or counts the other's profiles.
    #[test]
    fn runs_that_share_a_build_folder_keep_their_own_profiles() {
        let build = crate::run::target()
            .unwrap()
            .join("tmp")
            .join("coverage-profiles");
        let _ = std::fs::remove_dir_all(&build);
        let first = Profiles::new(&build, 1).unwrap();
        let mine = first.folder.join("kepler-1.profraw");
        std::fs::write(&mine, "").unwrap();
        let second = Profiles::new(&build, 2).unwrap();
        assert!(
            mine.exists(),
            "the second run deleted the first one's profile"
        );
        assert!(second.files().is_err(), "{:?}", second.files());
        let theirs = second.folder.join("kepler-2.profraw");
        std::fs::write(&theirs, "").unwrap();
        assert_eq!(first.files().unwrap(), [mine.display().to_string()]);
        drop(second);
        assert!(!theirs.exists());
        assert_eq!(first.files().unwrap(), [mine.display().to_string()]);
        drop(first);
        std::fs::remove_dir_all(&build).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn names_each_test_program_that_fails() {
        let tests: Vec<TestProgram> = ["0", "1", "0", "3", "none"]
            .iter()
            .enumerate()
            .map(|(i, code)| TestProgram {
                name: format!("test{i}"),
                program: (*code).into(),
                folder: "/".into(),
            })
            .collect();
        let start = |test: &TestProgram| match test.program.as_str() {
            "none" => command("/no/such/program", &[]),
            code => command("sh", &["-c", &format!("exit {code}")]),
        };
        let why = run_all(&tests, start).unwrap_err();
        for (i, fails) in [false, true, false, true, true].into_iter().enumerate() {
            assert_eq!(why.contains(&format!("test{i}")), fails, "{why}");
        }
        assert_eq!(run_all(&tests[..1], start), Ok(()));
        assert!(run_all(&[], start).is_err());
    }
}
