//! The real runtime in a browser: UGAS, physics with Jolt, regions and a block's systems, as a game
//! runs them. The drift project of `crates/sim/runtime/tests/project` runs natively, with its block
//! in wasmtime, and as wasm with its block in JavaScript's WebAssembly. All three must give the same
//! state hash after each tick.
//!
//! Jolt is C++, so the runtime needs the wasi-sdk to build for a browser: `WASI_SDK_PATH`, or the
//! one that `cargo xtask tools` downloads. Node stands in for the browser, or `KEPLER_JS` names
//! another program, as in `web.rs`.

mod build;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use build::build;
use kepler_script::{Engine, Script};
use kepler_test_runtime::{RUNS, pack, play, unpack};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap()
}

/// Each file below `folder`, by its path from `under`.
fn files(folder: &Path, under: &Path, into: &mut BTreeMap<String, Vec<u8>>) {
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, under, into);
        } else {
            let name = path.strip_prefix(under).unwrap().to_str().unwrap();
            into.insert(name.replace('\\', "/"), fs::read(&path).unwrap());
        }
    }
}

/// The wasi-sdk: `WASI_SDK_PATH`, or the newest that `cargo xtask tools` downloaded.
fn wasi_sdk() -> PathBuf {
    if let Some(path) = std::env::var_os("WASI_SDK_PATH") {
        return path.into();
    }
    let cache = Path::new(&std::env::var_os("HOME").expect("HOME")).join(".cache/kepler");
    let found = fs::read_dir(&cache).into_iter().flatten().flatten();
    let mut sdks: Vec<PathBuf> = found
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("wasi-sdk-")
        })
        .collect();
    sdks.sort();
    sdks.pop()
        .expect("no wasi-sdk: run `cargo xtask tools`, or set WASI_SDK_PATH")
}

/// The harness of `tests/runtime` for a browser, optimized. In its own folder, as in `build`.
fn harness() -> Vec<u8> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("runtime-web");
    let status = Command::new(env!("CARGO"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .args(["rustc", "--quiet", "--locked", "--release"])
        .args([
            "-p",
            "kepler-test-runtime",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .args(["--crate-type", "cdylib", "--target-dir"])
        .arg(&folder)
        .env("WASI_SDK_PATH", wasi_sdk())
        .status()
        .unwrap();
    assert!(
        status.success(),
        "kepler-test-runtime doesn't build for a browser"
    );
    fs::read(folder.join("wasm32-unknown-unknown/release/kepler_test_runtime.wasm")).unwrap()
}

/// Runs `run.mjs` and returns what it prints.
fn javascript(files: &[PathBuf]) -> String {
    let runner = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/runtime/run.mjs");
    let program = std::env::var("KEPLER_JS").unwrap_or_else(|_| "node".into());
    let mut command = Command::new(&program);
    if program.ends_with("jsc") {
        command.arg("-m").arg(runner).arg("--");
    } else {
        command.arg(runner);
    }
    let output = command.args(files).output();
    let output = output.unwrap_or_else(|e| panic!("{program}: {e}"));
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{program}: {errors}");
    String::from_utf8(output.stdout).unwrap()
}

fn same(left: &str, right: &str) {
    for (left, right) in left.lines().zip(right.lines()) {
        assert_eq!(left, right);
    }
    assert_eq!(left.lines().count(), right.lines().count());
}

/// `Warm`, the example of #943, warms `thing-1` once. `Shun`, the example of #976, keeps `thing-2`
/// out of the region that would warm it. `Owner`, the example of #1040, follows who holds the seat
/// that controls `thing-1`.
#[test]
fn the_runtime_gives_the_same_hashes_natively_in_wasmtime_and_in_a_browser() {
    let source = root().join("crates/sim/runtime/tests/project");
    let mut project = BTreeMap::new();
    files(&source, &source, &mut project);
    let project = pack(&project);
    let drift = build("kepler-runtime-test-drift");

    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("runtime");
    fs::create_dir_all(&folder).unwrap();
    let modules = [harness(), project.clone(), drift.clone()];
    let paths: Vec<PathBuf> = ["runtime.wasm", "project", "drift.wasm"]
        .iter()
        .zip(modules)
        .map(|(name, bytes)| {
            let path = folder.join(name);
            fs::write(&path, bytes).unwrap();
            path
        })
        .collect();
    let browser = javascript(&paths);

    let files = unpack(&project);
    let engine = Engine::new();
    let wasmtime = play(&files, || Script::wasm(&engine, &drift).unwrap());
    same(&browser, &wasmtime);
    let native = play(&files, || {
        Script::native(kepler_runtime_test_drift::SCRIPT).unwrap()
    });
    same(&native, &wasmtime);

    // A hash after each tick, and no failure.
    for (system, ticks) in RUNS {
        let lines = native
            .lines()
            .filter(|l| l.starts_with(&format!("{system} tick")));
        let hashes = lines.filter(|l| l.rsplit(' ').next().unwrap().len() == 16);
        assert_eq!(hashes.count(), ticks as usize, "{native}");
    }
    assert_eq!(native.lines().count(), 40 + 120 + 40 + 8, "{native}");
    for speed in [
        "Warm thing-1: Speed Some(2.0)",
        "Shun thing-2: Speed Some(1.0)",
        // Player 0 holds the role that controls `thing-1` again.
        "Owner thing-1: owner Some([0.0])",
        "Owner thing-2: owner None",
    ] {
        assert!(native.lines().any(|l| l == speed), "{native}");
    }
}
