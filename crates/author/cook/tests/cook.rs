//! Cooks real script crates of this workspace.

use std::{
    fs,
    path::{Path, PathBuf},
};

use kepler_cook::{Cook, Error, Hash, Store};

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cook")
        .join(name)
}

/// Its own build folder, because the cargo that runs this test can hold the lock of the usual one.
fn cook(build: &str, store: &str) -> Cook {
    Cook::new(folder(build), Store::new(folder(store)))
}

fn manifest(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(path)
}

#[test]
fn the_same_source_gives_the_same_hash() {
    let store = folder("store-same");
    let _ = fs::remove_dir_all(&store);
    let combat = manifest("../../../sdk/examples/combat/Cargo.toml");
    let first = cook("build-a", "store-same").cook(&combat).unwrap();
    // Another build folder, so that nothing is reused.
    let second = cook("build-b", "store-same").cook(&combat).unwrap();
    assert_eq!(first, second);
    assert_eq!(
        first.names,
        ["ExecCalc_ArmorPenetration", "WaitForHealthThreshold"]
    );
    let bytes = fs::read(&first.path).unwrap();
    assert_eq!(Hash::of(&bytes), first.hash);
    assert_eq!(fs::read_dir(&store).unwrap().count(), 1);
}

#[test]
fn refuses_f64_sin() {
    let sine = manifest("tests/scripts/sine/Cargo.toml");
    let error = cook("build-sine", "store-sine").cook(&sine).unwrap_err();
    let Error::Lints(text) = &error else {
        panic!("{error}");
    };
    assert!(text.contains("f64::sin"), "{text}");
    assert!(!folder("store-sine").exists());
}

#[test]
fn refuses_f64_sin_in_release_only() {
    let release = manifest("tests/scripts/release/Cargo.toml");
    let error = cook("build-release", "store-release")
        .cook(&release)
        .unwrap_err();
    let Error::Lints(text) = &error else {
        panic!("{error}");
    };
    assert!(text.contains("f64::sin"), "{text}");
    assert!(!folder("store-release").exists());
}

#[test]
fn refuses_a_static_from_outside_the_folder() {
    let escapes = manifest("tests/scripts/escapes/Cargo.toml");
    let error = cook("build-escapes", "store-escapes")
        .cook(&escapes)
        .unwrap_err();
    let Error::Static { file, line } = &error else {
        panic!("{error}");
    };
    assert!(file.ends_with("escapes/outside.rs"), "{}", file.display());
    assert_eq!(*line, 5);
    assert!(!folder("store-escapes").exists());
}

#[test]
fn refuses_a_static() {
    let keeps = manifest("tests/scripts/keeps/Cargo.toml");
    let error = cook("build-keeps", "store-keeps").cook(&keeps).unwrap_err();
    let Error::Static { file, line } = &error else {
        panic!("{error}");
    };
    assert!(file.ends_with("keeps/src/lib.rs"), "{}", file.display());
    assert_eq!(*line, 7);
    assert!(!folder("store-keeps").exists());
}

#[test]
fn refuses_a_crate_that_is_not_a_script() {
    // It depends on more than `kepler-sdk`.
    let script = manifest("../../sim/script/Cargo.toml");
    let error = cook("build-other", "store-other")
        .cook(&script)
        .unwrap_err();
    assert!(matches!(error, Error::NotAScript(_)), "{error}");
}
