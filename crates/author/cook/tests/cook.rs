//! Cooks real script crates of this workspace.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    thread,
    time::Duration,
};

use kepler_cook::{Cook, Error, Hash, Store};

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("cook")
        // Tests that run again don't share folders with the first run.
        .join(std::env::var_os("KEPLER_COOK_AGAIN").unwrap_or_default())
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
fn refuses_a_cfg_on_clippy() {
    let _ = fs::remove_dir_all(folder("store-clippy"));
    let clippy = manifest("tests/scripts/clippy/Cargo.toml");
    let error = cook("build-clippy", "store-clippy")
        .cook(&clippy)
        .unwrap_err();
    let Error::Clippy { file, line } = &error else {
        panic!("{error}");
    };
    assert!(file.ends_with("clippy/src/lib.rs"), "{}", file.display());
    assert_eq!(*line, 16);
    assert!(!folder("store-clippy").exists());
}

#[test]
fn refuses_f64_sin_with_a_relative_build_folder() {
    // Relative to this test's folder, which isn't the one cargo runs Clippy in. Not through `/`,
    // which every folder reaches with enough `..`.
    let here = std::env::current_dir().unwrap();
    let build = folder("build-relative");
    let shared = here.ancestors().find(|a| build.starts_with(a)).unwrap();
    let up = here.strip_prefix(shared).unwrap().components().count();
    let relative: PathBuf = std::iter::repeat_n(Path::new(".."), up)
        .chain([build.strip_prefix(shared).unwrap()])
        .collect();
    let sine = manifest("tests/scripts/sine/Cargo.toml");
    let error = Cook::new(relative, Store::new(folder("store-relative")))
        .cook(&sine)
        .unwrap_err();
    let Error::Lints(text) = &error else {
        panic!("{error}");
    };
    assert!(text.contains("f64::sin"), "{text}");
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
fn refuses_a_static_in_a_native_build_only() {
    let _ = fs::remove_dir_all(folder("store-native-escapes"));
    let native = manifest("tests/scripts/native-escapes/Cargo.toml");
    let error = cook("build-native-escapes", "store-native-escapes")
        .cook(&native)
        .unwrap_err();
    let Error::Static { file, line } = &error else {
        panic!("{error}");
    };
    assert!(
        file.ends_with("native-escapes/outside.rs"),
        "{}",
        file.display()
    );
    assert_eq!(*line, 6);
    assert!(!folder("store-native-escapes").exists());
}

#[test]
fn cooks_a_script_that_embeds_a_text() {
    let embeds = manifest("tests/scripts/embeds/Cargo.toml");
    let cooked = cook("build-embeds", "store-embeds").cook(&embeds).unwrap();
    assert_eq!(cooked.names, ["ExecCalc_Lines"]);
}

/// A copy of the script `panics` at `to`, in a workspace of its own.
fn copy_of_panics(to: &Path) -> PathBuf {
    let _ = fs::remove_dir_all(to);
    fs::create_dir_all(to.join("src")).unwrap();
    for file in ["src/lib.rs", "src/part.rs"] {
        fs::copy(manifest("tests/scripts/panics").join(file), to.join(file)).unwrap();
    }
    let sdk = fs::canonicalize(manifest("../../../sdk")).unwrap();
    let text = format!(
        "[workspace]\n[package]\nname = \"kepler-cook-panics\"\nversion = \"0.0.0\"\n\
         edition = \"2024\"\n[dependencies]\nkepler-sdk = {{ path = {sdk:?} }}\n"
    );
    fs::write(to.join("Cargo.toml"), text).unwrap();
    // The engine's versions, without the crates that the script doesn't need.
    fs::copy(manifest("../../../Cargo.lock"), to.join("Cargo.lock")).unwrap();
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--offline"])
        .current_dir(to)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}");
    to.join("Cargo.toml")
}

#[test]
fn the_folder_of_a_script_does_not_change_its_bytes() {
    let near = copy_of_panics(&folder("moved"));
    let far = copy_of_panics(&folder("moved-further/with a space/down"));
    let inside = manifest("tests/scripts/panics/Cargo.toml");
    let cooked = [inside, near, far].map(|manifest| {
        let cooked = cook("build-moved", "store-moved").cook(&manifest).unwrap();
        assert_eq!(cooked.names, ["ExecCalc_Panics"]);
        cooked
    });
    assert_eq!(cooked[0].hash, cooked[1].hash);
    assert_eq!(cooked[1].hash, cooked[2].hash);
    let bytes = fs::read(&cooked[0].path).unwrap();
    let has = |text: &str| bytes.windows(text.len()).any(|w| w == text.as_bytes());
    assert!(has("script/src/lib.rs"));
    // Neither the folders of the engine and of cargo's home, nor the build's.
    for folder in [
        env!("CARGO_MANIFEST_DIR"),
        env!("CARGO_TARGET_TMPDIR"),
        "/.cargo/",
    ] {
        assert!(!has(folder), "{folder}");
    }
}

#[cfg(unix)]
#[test]
fn follows_a_link_to_a_folder_only_if_rustc_does() {
    use std::os::unix::fs::symlink;

    let script = folder("linked");
    let manifest = copy_of_panics(&script);
    // Links that go round, and one that leads nowhere.
    symlink(".", script.join("src/here")).unwrap();
    symlink("..", script.join("src/up")).unwrap();
    symlink("nowhere.rs", script.join("src/gone.rs")).unwrap();
    let cook = cook("build-linked", "store-linked");
    cook.cook(&manifest).unwrap();

    // A module in a linked folder is code.
    let module =
        "use std::sync::atomic::AtomicU32;\npub static HITS: AtomicU32 = AtomicU32::new(0);\n";
    fs::create_dir(script.join("elsewhere")).unwrap();
    fs::write(script.join("elsewhere/mod.rs"), module).unwrap();
    symlink("../elsewhere", script.join("src/linked")).unwrap();
    let library = script.join("src/lib.rs");
    let source = fs::read_to_string(&library).unwrap();
    fs::write(
        &library,
        source.replace("mod part;", "mod part;\npub mod linked;"),
    )
    .unwrap();
    let error = cook.cook(&manifest).unwrap_err();
    let Error::Static { file, line } = &error else {
        panic!("{error}");
    };
    assert!(
        file.ends_with("linked/elsewhere/mod.rs"),
        "{}",
        file.display()
    );
    assert_eq!(*line, 2);

    // Another machine can have another module there.
    let outside = folder("linked-outside");
    let _ = fs::remove_dir_all(&outside);
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("mod.rs"), "").unwrap();
    fs::remove_file(script.join("src/linked")).unwrap();
    symlink(&outside, script.join("src/linked")).unwrap();
    let error = cook.cook(&manifest).unwrap_err();
    let Error::Outside { file } = &error else {
        panic!("{error}");
    };
    assert!(
        file.ends_with("linked-outside/mod.rs"),
        "{}",
        file.display()
    );
}

/// Runs other tests of this file again, where the environment and a cargo config would make cook
/// check other code than a game runs.
#[test]
fn ignores_the_environment_and_the_config_of_the_folder() {
    let here = folder("hostile");
    fs::create_dir_all(here.join(".cargo")).unwrap();
    fs::write(
        here.join(".cargo/config.toml"),
        "[build]\ntarget = \"wasm32-unknown-unknown\"\nrustc-wrapper = \"no-such-wrapper\"\n\
         [profile.release]\ndebug-assertions = true\n",
    )
    .unwrap();
    let again = |variables: &[(&str, &str)]| {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "refuses_a_static_in_a_native_build_only",
                "refuses_f64_sin_in_release_only",
                "the_same_source_gives_the_same_hash",
            ])
            .current_dir(&here)
            .env("KEPLER_COOK_AGAIN", "again")
            .envs(variables.iter().copied())
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{variables:?}: {text}");
        assert!(text.contains("3 passed"), "{text}");
    };
    // The config alone, then with the variables.
    again(&[]);
    again(&[
        ("CARGO_BUILD_TARGET", "wasm32-unknown-unknown"),
        ("CARGO_PROFILE_RELEASE_DEBUG_ASSERTIONS", "true"),
        (
            "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_LINKER",
            "no-such-linker",
        ),
        ("RUSTC", "no-such-rustc"),
        ("RUSTC_WRAPPER", "no-such-wrapper"),
        ("RUSTC_WORKSPACE_WRAPPER", "no-such-wrapper"),
        ("RUSTFLAGS", "--no-such-flag"),
        ("RUSTUP_TOOLCHAIN", "no-such-toolchain"),
    ]);
}

#[test]
fn refuses_a_dependency_of_a_native_build_only() {
    let _ = fs::remove_dir_all(folder("store-native-dep"));
    let native = manifest("tests/scripts/native-dep/Cargo.toml");
    let error = cook("build-native-dep", "store-native-dep")
        .cook(&native)
        .unwrap_err();
    let Error::NotAScript(why) = &error else {
        panic!("{error}");
    };
    assert!(why.contains("depends on kepler-math"), "{why}");
    assert!(!folder("store-native-dep").exists());
}

#[test]
fn waits_for_another_cook_in_the_same_build_folder() {
    let combat = manifest("../../../sdk/examples/combat/Cargo.toml");
    let cook = cook("build-wait", "store-wait");
    // Built once, so that without the lock the next cook ends well within the wait below.
    cook.cook(&combat).unwrap();
    let lock = fs::File::open(folder("build-wait").join("kepler-cook/lock")).unwrap();
    lock.lock().unwrap();
    let (sender, receiver) = mpsc::channel();
    let thread = thread::spawn(move || sender.send(cook.cook(&combat).map(|c| c.hash)));
    let early = receiver.recv_timeout(Duration::from_secs(10));
    assert!(early.is_err(), "it cooked while another held the lock");
    lock.unlock().unwrap();
    receiver.recv().unwrap().unwrap();
    thread.join().unwrap().unwrap();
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
