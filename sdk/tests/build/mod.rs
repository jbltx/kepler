use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// Builds a script crate as people will: for wasm, optimized. It uses its own folder, because the
/// cargo that runs this test can hold the lock of the usual one.
pub fn build(package: &str) -> Vec<u8> {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("scripts");
    let status = cargo(package, &folder).status().unwrap();
    assert!(status.success(), "{package} doesn't build");
    let name = package.replace('-', "_") + ".wasm";
    fs::read(folder.join("wasm32-unknown-unknown/release").join(name)).unwrap()
}

/// More arguments go to rustc.
pub fn cargo(package: &str, folder: &Path) -> Command {
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")))
        .args(["rustc", "--quiet", "--locked", "--release", "-p", package])
        .args(["--target", "wasm32-unknown-unknown"])
        .args(["--crate-type", "cdylib", "--target-dir"])
        .arg(folder)
        // The engine resets all memory after a call. The stack has 1 MiB if nobody says otherwise.
        .args(["--", "-C", "link-arg=-zstack-size=32768"]);
    cargo
}
