//! Fuzzing of what takes bytes from outside: snapshots, replay files, the hub's messages and UGAS
//! documents. The targets are in `fuzz/`, a workspace of its own, built with libFuzzer's coverage on
//! the pinned toolchain. A PR runs all of them at once for [`SHORT`] seconds, the nightly run for
//! longer, from the corpus that the nights before found.
//!
//! A panic, a timeout or too much memory fails the gate. It prints the input, and CI attaches it.
//! Once fixed, the input goes into `fuzz/regressions/<target>/`, which every run tries first.

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
};

use crate::{
    Result,
    run::{output, show_command, target},
};

pub struct Target {
    pub name: &'static str,
    /// Folders of real files to start from, next to the seeds that the target writes itself.
    pub seeds: &'static [&'static str],
}

/// Each is a `[[bin]]` of `fuzz/Cargo.toml`.
pub const TARGETS: [Target; 4] = [
    Target {
        name: "snapshot",
        seeds: &[],
    },
    Target {
        name: "replay",
        seeds: &[],
    },
    Target {
        name: "protocol",
        seeds: &[],
    },
    Target {
        name: "ugas_document",
        seeds: &[
            "gates/ugas/conformance/valid",
            "gates/ugas/conformance/invalid",
        ],
    },
];

/// Seconds for each target on a PR. They run at the same time, so the gate waits about this long.
pub const SHORT: u64 = 30;

/// What libFuzzer allows one input: seconds, and megabytes of memory. More is a finding, also when
/// a person runs a finding again.
const LIMITS: [&str; 2] = ["-timeout=10", "-rss_limit_mb=2048"];

/// What `cargo fuzz` gives rustc without a sanitizer. All of it works on a stable toolchain.
const FLAGS: &str = "-Cpasses=sancov-module \
    -Cllvm-args=-sanitizer-coverage-level=4 \
    -Cllvm-args=-sanitizer-coverage-inline-8bit-counters \
    -Cllvm-args=-sanitizer-coverage-pc-table \
    -Cllvm-args=-sanitizer-coverage-trace-compares \
    --cfg fuzzing";

const MANIFEST: &str = "fuzz/Cargo.toml";
const REGRESSIONS: &str = "fuzz/regressions";

/// The fuzz targets would link only with the flags above. Lints and tests build here without them.
fn checks_folder() -> Result<PathBuf> {
    Ok(target()?.join("fuzz-checks"))
}

fn fuzz_folder() -> Result<PathBuf> {
    Ok(target()?.join("fuzz"))
}

/// Where the runs keep their corpus and what they find. CI attaches `artifacts`.
pub fn work_folder() -> Result<PathBuf> {
    Ok(fuzz_folder()?.join("work"))
}

fn host() -> Result<String> {
    let info = output("rustc", &["-vV"])?;
    let host = info.lines().find_map(|line| line.strip_prefix("host: "));
    host.map(str::to_owned)
        .ok_or_else(|| "rustc -vV names no host".into())
}

/// The fuzz workspace starts from the main `Cargo.lock`, so it builds the versions that the gates
/// check. Cargo only adds what fuzzing needs, such as libFuzzer.
fn lock() -> Result {
    fs::copy("Cargo.lock", "fuzz/Cargo.lock")
        .map(|_| ())
        .map_err(|e| format!("can't copy Cargo.lock to fuzz/: {e}"))
}

/// `cargo <first> <args>` on the fuzz workspace, building in `folder`.
fn cargo(args: &[&str], folder: &Path) -> Command {
    let (first, rest) = args.split_first().expect("a cargo command");
    let mut command = Command::new("cargo");
    command
        .args([first, "--manifest-path", MANIFEST, "--target-dir"])
        .arg(folder)
        .args(rest);
    command
}

/// The gate: format, lints and tests of `fuzz/`, then a short run of each target.
pub fn check() -> Result {
    lock()?;
    show_command(Command::new("cargo").args(["fmt", "--manifest-path", MANIFEST, "--check"]))?;
    let checks = checks_folder()?;
    let lints = ["clippy", "--all-targets", "--quiet", "--", "-D", "warnings"];
    show_command(&mut cargo(&lints, &checks))?;
    show_command(&mut cargo(&["test", "--lib", "--quiet"], &checks))?;
    run(SHORT)
}

/// Builds the targets and returns the folder of their programs.
fn build() -> Result<PathBuf> {
    lock()?;
    let host = host()?;
    let folder = fuzz_folder()?;
    // With `--target`, the flags skip build scripts and proc macros, which can't link with them.
    let args = ["build", "--release", "--bins", "--quiet", "--target", &host];
    show_command(cargo(&args, &folder).env("RUSTFLAGS", FLAGS))?;
    Ok(folder.join(host).join("release"))
}

/// The seconds of `--seconds`. libFuzzer reads 0 as no limit, which would never end.
pub fn seconds(text: &str) -> Result<u64> {
    match text.parse() {
        Ok(0) => Err("fuzz --seconds needs at least 1 s: 0 would run without end".into()),
        Ok(seconds) => Ok(seconds),
        Err(_) => Err(format!("not a number of seconds: {text}")),
    }
}

/// Runs each target for `seconds`, all at the same time.
pub fn run(seconds: u64) -> Result {
    let programs = build()?;
    let work = work_folder()?;
    let mut running = vec![];
    for target in &TARGETS {
        let program = programs.join(target.name);
        running.push((target, start(target, &program, &work, seconds)?));
    }
    let mut failed = vec![];
    for (target, child) in running {
        let status = finish(child, target)?;
        let found = artifacts(&work, target)?;
        if status.success() && found.is_empty() {
            println!("fuzz {}: nothing found in {seconds} s", target.name);
        } else {
            failed.push(report(target, &work, &found)?);
        }
    }
    match failed.is_empty() {
        true => Ok(()),
        false => Err(failed.join("\n\n")),
    }
}

fn start(target: &Target, program: &Path, work: &Path, seconds: u64) -> Result<Child> {
    let name = target.name;
    let fail = |e: std::io::Error| format!("fuzz {name}: {e}");
    let [seeds, corpus, found] = ["seeds", "corpus", "artifacts"].map(|f| work.join(f).join(name));
    for folder in [&seeds, &found] {
        let _ = fs::remove_dir_all(folder);
    }
    for folder in [&seeds, &corpus, &found] {
        fs::create_dir_all(folder).map_err(fail)?;
    }
    // The target writes the seeds that only the engine can make, such as a save.
    let out = Command::new(program)
        .env("KEPLER_FUZZ_SEEDS", &seeds)
        .stdin(Stdio::null())
        .output()
        .map_err(fail)?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!(
            "fuzz {name}: writing the seeds failed: {}\n{why}",
            out.status
        ));
    }
    let log = fs::File::create(work.join(format!("{name}.log"))).map_err(fail)?;
    let mut command = Command::new(program);
    command
        .arg(format!("-max_total_time={seconds}"))
        .args(LIMITS)
        .arg(format!("-artifact_prefix={}/", found.display()))
        // The first folder is the corpus, where new inputs go. It reads the others.
        .args([&corpus, &seeds]);
    let regressions = Path::new(REGRESSIONS).join(name);
    let others = target.seeds.iter().map(Path::new);
    command.args(others.chain([regressions.as_path()]).filter(|p| p.is_dir()));
    println!("$ {}", format!("{command:?}").replace('"', ""));
    command
        .stdout(log.try_clone().map_err(fail)?)
        .stderr(log)
        .spawn()
        .map_err(fail)
}

fn finish(mut child: Child, target: &Target) -> Result<std::process::ExitStatus> {
    child
        .wait()
        .map_err(|e| format!("fuzz {}: {e}", target.name))
}

fn artifacts(work: &Path, target: &Target) -> Result<Vec<PathBuf>> {
    let folder = work.join("artifacts").join(target.name);
    let entries = fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    let mut found: Vec<_> = entries.filter_map(|e| Some(e.ok()?.path())).collect();
    found.sort();
    Ok(found)
}

/// What a person needs to see the finding again, and to keep it from coming back.
fn report(target: &Target, work: &Path, found: &[PathBuf]) -> Result<String> {
    let name = target.name;
    let log = fs::read_to_string(work.join(format!("{name}.log"))).unwrap_or_default();
    let mut text = format!(
        "fuzz {name} found a problem. The end of its log:\n{}",
        tail(&log)
    );
    for path in found {
        let bytes = fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        text += &format!("\n\ninput {} ({} bytes)", path.display(), bytes.len());
        if bytes.len() <= 16 << 10 {
            text += &format!(", in base64:\n{}", base64(&bytes));
        }
        text += &format!(
            "\n\nSee it again: cargo xtask fuzz --run {name} <file>\n\
             Once it's fixed, add the file to {REGRESSIONS}/{name}/: each run tries it first."
        );
    }
    if found.is_empty() {
        text += "\n\nIt wrote no input: the log says why.";
    }
    Ok(text)
}

/// The panic and libFuzzer's summary, without the statistics before them.
fn tail(log: &str) -> String {
    let lines: Vec<&str> = log.lines().filter(|l| !l.starts_with('#')).collect();
    lines[lines.len().saturating_sub(40)..].join("\n")
}

/// Runs a target on the given inputs once, to see a finding again.
pub fn inputs(name: &str, files: &[&str], here: Option<&Path>) -> Result {
    if !TARGETS.iter().any(|t| t.name == name) {
        let names: Vec<_> = TARGETS.iter().map(|t| t.name).collect();
        return Err(format!("no fuzz target {name}, only {}", names.join(", ")));
    }
    let here = here.unwrap_or(Path::new("."));
    let program = build()?.join(name);
    show_command(&mut again(&program, files, here))
}

/// With the limits of the gate, so that a timeout or too much memory shows again.
fn again(program: &Path, files: &[&str], here: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .args(LIMITS)
        .args(files.iter().map(|f| here.join(f)));
    command
}

/// Removes the builds of our own crates, which change with every commit, before CI saves its cache.
pub fn clean() -> Result {
    lock()?;
    let metadata = output(
        "cargo",
        &[
            "metadata",
            "--format-version",
            "1",
            "--manifest-path",
            MANIFEST,
        ],
    )?;
    let metadata: serde_json::Value = serde_json::from_str(&metadata).map_err(|e| e.to_string())?;
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    let ours = packages.iter().filter(|p| p["source"].is_null());
    let mut args = vec!["clean".to_owned()];
    for package in ours {
        let name = package["name"].as_str().ok_or("a package without a name")?;
        args.extend(["-p".into(), name.into()]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    show_command(&mut cargo(&args, &checks_folder()?))?;
    let host = host()?;
    let fuzzing = [&args[..], &["--release", "--target", &host]].concat();
    show_command(cargo(&fuzzing, &fuzz_folder()?).env("RUSTFLAGS", FLAGS))
}

/// So that a person can copy an input from the log of CI: `base64 -d`.
fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, &b)| n | u32::from(b) << (16 - 8 * i));
        for i in 0..4 {
            text.push(match i <= chunk.len() {
                true => char::from(DIGITS[(n >> (18 - 6 * i) & 63) as usize]),
                false => '=',
            });
        }
        if text.len() % 77 == 76 {
            text.push('\n');
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..")
    }

    #[test]
    fn base64_is_what_base64_d_reads() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(&[0, 255, 16, 128]), "AP8QgA==");
        let long = base64(&[7; 300]);
        assert!(long.lines().all(|line| line.len() <= 76), "{long}");
        assert_eq!(long.replace('\n', "").len(), 400);
    }

    /// A target that isn't a program of `fuzz/` fails every run, and one that isn't listed never runs.
    #[test]
    fn the_targets_are_the_programs_of_fuzz() {
        let manifest: toml::Table = fs::read_to_string(root().join(MANIFEST))
            .unwrap()
            .parse()
            .unwrap();
        let bins = manifest["bin"].as_array().unwrap();
        let mut programs: Vec<_> = bins.iter().map(|b| b["name"].as_str().unwrap()).collect();
        let mut names: Vec<_> = TARGETS.iter().map(|t| t.name).collect();
        programs.sort_unstable();
        names.sort_unstable();
        assert_eq!(programs, names);
        for target in &TARGETS {
            for folder in target.seeds {
                assert!(root().join(folder).is_dir(), "{folder}");
            }
        }
    }

    /// Only the log of the run, and only the end of it, goes into the report.
    #[test]
    fn a_report_holds_the_panic_and_the_input() {
        let work = std::env::temp_dir().join(format!("kepler-fuzz-report-{}", std::process::id()));
        let found = work.join("artifacts/protocol");
        fs::create_dir_all(&found).unwrap();
        let mut log: Vec<String> = (0..100).map(|i| format!("#{i} NEW cov: {i}")).collect();
        log.push("thread '<unnamed>' panicked at src/lib.rs:1:1:".into());
        log.push("SUMMARY: libFuzzer: deadly signal".into());
        fs::write(work.join("protocol.log"), log.join("\n")).unwrap();
        fs::write(found.join("crash-1"), b"foo").unwrap();
        let target = &TARGETS[2];
        let text = report(target, &work, &artifacts(&work, target).unwrap()).unwrap();
        fs::remove_dir_all(&work).unwrap();
        assert!(text.contains("panicked at src/lib.rs"), "{text}");
        assert!(text.contains("(3 bytes), in base64:\nZm9v"), "{text}");
        assert!(text.contains("fuzz/regressions/protocol/"), "{text}");
        assert!(!text.contains("NEW cov"), "{text}");
    }

    #[test]
    fn seeing_a_finding_again_keeps_the_limits() {
        let command = again(Path::new("fuzz/protocol"), &["crash-1"], Path::new("/here"));
        let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args, ["-timeout=10", "-rss_limit_mb=2048", "/here/crash-1"]);
    }

    #[test]
    fn zero_seconds_is_refused() {
        assert!(seconds("0").unwrap_err().contains("at least 1 s"));
        assert_eq!(seconds("1"), Ok(1));
        assert_eq!(seconds("600"), Ok(600));
        assert!(seconds("x").unwrap_err().contains("not a number"));
        assert!(seconds("-1").is_err());
    }

    #[test]
    fn ci_runs_the_short_and_the_long_fuzzing() {
        let nightly = include_str!("../../.github/workflows/nightly.yml");
        assert!(nightly.contains("cargo xtask fuzz --seconds"));
        let ci = include_str!("../../.github/workflows/ci.yml");
        assert!(ci.contains("cargo xtask fuzz --clean"));
    }
}
