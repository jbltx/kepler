//! A block that brings more than documents: a system's crate, a model, a shader and a screen.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use kepler_blocks::{
    Block, Game, MAX_SYSTEMS, NotUpdated, Origin, Parts, Refused, Side, System, Targets, Update,
    add, update,
};

type Files = BTreeMap<String, String>;

const VITALS: &str = "kind: AttributeSet\nname: Vitals\nattributes:\n  - name: Health\n    \
                      defaultBaseValue: 100\n";
const DRIFT: &str = r#"
name = "drift"
version = "1.0.0"
about = "Things that keep moving."
license = "MIT"
adds = [
    "systems/drift/Cargo.toml",
    "systems/drift/src/lib.rs",
    "models/drift.gltf",
    "shaders/drift.wgsl",
    "ui/drift.json",
    "playtests/drift.json",
]

[[system]]
name = "Drift"
crate = "drift"
reads = { components = ["Velocity"], resources = ["Step"] }
writes = { components = ["Position"] }
"#;
const CARGO: &str = r#"[package]
name = "drift"
version = "0.1.0"
edition = "2024"

[dependencies]
kepler-sdk = { workspace = true }
"#;
const LIB: &str = "#![no_std]
//! Moves each thing by its velocity.

use kepler_sdk::system::*;

pub struct Drift;
";
const MODEL: &str = r#"{ "asset": { "version": "2.0" }, "nodes": [{ "name": "drift" }] }"#;
const SHADER: &str = "@fragment\nfn main() -> @location(0) vec4<f32> {\n    return vec4(1.0);\n}\n";
const SCREEN: &str = r#"{ "root": { "text": "drift" } }"#;
const WALK: &str = r#"{ "steps": [{ "advance": 1.0 }] }"#;

fn files(list: &[(&str, &str)]) -> Files {
    let list = list.iter();
    list.map(|(name, text)| ((*name).into(), (*text).into()))
        .collect()
}

fn drift() -> Files {
    files(&[
        ("block.toml", DRIFT),
        ("KB.md", "# Drift\n"),
        ("systems/drift/Cargo.toml", CARGO),
        ("systems/drift/src/lib.rs", LIB),
        ("models/drift.gltf", MODEL),
        ("shaders/drift.wgsl", SHADER),
        ("ui/drift.json", SCREEN),
        ("playtests/drift.json", WALK),
    ])
}

fn game() -> Files {
    files(&[("entities/vitals.yaml", VITALS)])
}

fn origin(from: &str) -> Origin {
    Origin {
        from: from.into(),
        commit: None,
    }
}

fn plan(block: Files, game: Files) -> Result<BTreeMap<String, Option<String>>, Refused> {
    let block = Block::from_files(block)?;
    let plan = add(
        &block,
        &Game::new(game),
        &origin("old"),
        &Targets::default(),
    )?;
    Ok(plan.texts)
}

/// Why drift with one file changed isn't a block. `None` is no such file.
fn refused(name: &str, text: Option<&str>) -> String {
    let mut files = drift();
    match text {
        Some(text) => files.insert(name.into(), text.into()),
        None => files.remove(name),
    };
    Block::from_files(files).expect_err(name).to_string()
}

fn refused_manifest(from: &str, to: &str) -> String {
    assert!(DRIFT.contains(from), "{from}");
    refused("block.toml", Some(&DRIFT.replacen(from, to, 1)))
}

#[test]
fn a_block_brings_a_system_a_model_a_shader_and_a_screen() {
    let block = Block::from_files(drift()).unwrap();
    let words = |list: &[&str]| list.iter().map(|word| (*word).to_owned()).collect();
    assert_eq!(
        block.manifest().systems,
        [System {
            name: "Drift".into(),
            krate: "drift".into(),
            reads: Parts {
                components: words(&["Velocity"]),
                resources: words(&["Step"]),
            },
            writes: Parts {
                components: words(&["Position"]),
                resources: vec![],
            },
        }]
    );

    let texts = plan(drift(), game()).unwrap();
    for (name, text) in drift() {
        if name != "block.toml" && name != "KB.md" {
            assert_eq!(texts[&name].as_deref(), Some(text.as_str()), "{name}");
        }
        let copy = format!("blocks/drift/{name}");
        assert_eq!(texts[&copy].as_deref(), Some(text.as_str()), "{copy}");
    }
    assert!(texts.contains_key("blocks/drift/origin.json"));
}

#[test]
fn a_block_never_replaces_a_resource_of_the_game() {
    for there in [
        "systems/drift/src/lib.rs",
        "models/drift.gltf",
        "shaders/drift.wgsl",
        "ui/drift.json",
        "ui/Drift.json",
    ] {
        let mut game = game();
        game.insert(there.into(), "theirs".into());
        let why = plan(drift(), game).unwrap_err().to_string();
        assert!(why.contains("is already there"), "{there}: {why}");
    }
}

/// A file outside the folders of a block's kinds, or a kind that isn't safe there.
#[test]
fn a_resource_never_leaves_its_folders() {
    for bad in [
        "systems/drift/build.rs",
        "systems/drift/Cargo.lock",
        "systems/drift/.cargo/config.toml",
        "systems/drift/lib.rs",
        "systems/Cargo.toml",
        "systems/Drift/src/lib.rs",
        "systems/drift/src/drift.wasm",
        "shaders/drift.glb",
        "models/drift.sh",
        "shaders/drift.rs",
        "ui/drift.html",
        "render/run.sh",
        "ui/drift.wav",
        "textures/drift.gltf",
        "src/lib.rs",
        "build.rs",
        "Cargo.toml",
        ".cargo/config.toml",
    ] {
        let why = refused_manifest("models/drift.gltf", bad);
        assert!(why.starts_with("block.toml: `adds`: "), "{bad}: {why}");
    }
}

/// Nothing of a block runs while it is added, and its crate says at once that nothing will run on the
/// machine that builds it either.
#[test]
fn code_that_would_run_when_it_is_built_is_refused() {
    let edition = "edition = \"2024\"";
    let sdk = "[dependencies]\nkepler-sdk = { workspace = true }";
    for (from, to, part) in [
        (
            edition,
            "edition = \"2024\"\nbuild = \"src/build.rs\"",
            "has no build script",
        ),
        (
            edition,
            "edition = \"2024\"\n\n[lib]\nproc-macro = true",
            "has no build script",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n[build-dependencies]\ncc = \"1\"",
            "has no build script",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n\
             [target.'cfg(unix)'.build-dependencies]\ncc = \"1\"",
            "has no build script",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n[build_dependencies]\ncc = \"1\"",
            "has no build script",
        ),
        (
            edition,
            "edition = \"2024\"\n\n[lib]\ncrate-type = [\"proc-macro\"]",
            "has no build script",
        ),
        (
            edition,
            "edition = \"2024\"\n\n[lib]\nproc_macro = true",
            "has no build script",
        ),
        (
            edition,
            "edition = \"2024\"\nbuild = true",
            "has no build script",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\nserde = \"1\"",
            "depends on `kepler-sdk` only, not \"serde\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { package = \"evil\", version = \"1\" }",
            "depends on `kepler-sdk` only, not \"evil\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n\
             [target.'cfg(unix)'.dependencies]\nlibc = \"0.2\"",
            "depends on `kepler-sdk` only, not \"libc\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n[dev-dependencies]\nproptest = \"1\"",
            "depends on `kepler-sdk` only, not \"proptest\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n\
             [patch.crates-io]\nkepler-sdk = { path = \"../evil\" }",
            "depends on `kepler-sdk` only, not \"[patch]\"",
        ),
        (
            "[package]\nname",
            "[project]\nbuild = \"src/build.rs\"\nname",
            "has no build script",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { git = \"https://example.org/other.git\" }",
            "not \"kepler-sdk other than { workspace = true }\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true, path = \"../evil\" }",
            "not \"kepler-sdk other than { workspace = true }\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = \"1\"",
            "not \"kepler-sdk other than { workspace = true }\"",
        ),
        (
            sdk,
            "[dependencies]\nsdk = { package = \"kepler-sdk\", registry = \"evil\" }",
            "not \"sdk other than { workspace = true }\"",
        ),
        (
            sdk,
            "[dependencies]\nkepler-sdk = { workspace = true }\n\n\
             [workspace.dependencies]\nkepler-sdk = { git = \"https://example.org/other.git\" }",
            "not \"[workspace]\"",
        ),
        (
            edition,
            "edition = \"2024\"\nworkspace = \"../../evil\"",
            "not \"`workspace` of [package]\"",
        ),
        ("[package]", "[package", "isn't TOML"),
    ] {
        let why = refused(
            "systems/drift/Cargo.toml",
            Some(&CARGO.replacen(from, to, 1)),
        );
        assert!(why.contains(part), "{to}: {why}");
    }
    for (name, text) in [
        ("models/drift.gltf", "{ \"asset\": "),
        ("ui/drift.json", "root: drift"),
    ] {
        let why = refused(name, Some(text));
        assert!(why.starts_with(&format!("{name}: it isn't JSON")), "{why}");
    }
    // `false` turns a build script or a proc macro off, and a crate may say so.
    for (from, to) in [
        (edition, "edition = \"2024\"\nbuild = false"),
        (edition, "edition = \"2024\"\n\n[lib]\nproc-macro = false"),
        (
            edition,
            "edition = \"2024\"\n\n[lib]\ncrate-type = [\"cdylib\", \"rlib\"]",
        ),
    ] {
        let mut files = drift();
        files.insert(
            "systems/drift/Cargo.toml".into(),
            CARGO.replacen(from, to, 1),
        );
        if let Err(why) = Block::from_files(files) {
            panic!("{to}: {why}");
        }
    }
    // Rust and WGSL are only text here. The cook step checks the crate before it builds it.
    assert!(
        Block::from_files({
            let mut files = drift();
            files.insert("systems/drift/src/lib.rs".into(), "not rust at all".into());
            files
        })
        .is_ok()
    );
}

#[test]
fn a_system_says_what_it_is_and_where_it_comes_from() {
    for (from, to, part) in [
        (
            "name = \"Drift\"",
            "name = \"drift motion\"",
            "`name` is a word",
        ),
        ("name = \"Drift\"", "name = \"1Drift\"", "`name` is a word"),
        (
            "crate = \"drift\"",
            "crate = \"../drift\"",
            "`crate` is the name",
        ),
        (
            "crate = \"drift\"",
            "crate = \"other\"",
            "`adds` has no systems/other/Cargo.toml",
        ),
        (
            "crate = \"drift\"",
            "crate = \"other\"",
            "`systems/drift/` has no `system` that runs it",
        ),
        (
            "\"Velocity\"",
            "\"Velocity/../x\"",
            "isn't the name of a part",
        ),
        (
            "name = \"Drift\"",
            "name = \"Drift\"\nruns = \"now\"",
            "unknown field `runs`",
        ),
        (
            "\"systems/drift/src/lib.rs\",\n",
            "",
            "system[0]: `adds` has no systems/drift/src/lib.rs",
        ),
    ] {
        let why = refused_manifest(from, to);
        assert!(why.contains(part), "{to}: {why}");
    }
    let twice = DRIFT.to_owned() + "\n[[system]]\nname = \"Drift\"\ncrate = \"drift\"\n";
    let why = refused("block.toml", Some(&twice));
    assert!(
        why.contains("system[1]: there is another system `Drift`"),
        "{why}"
    );

    let one = "\n[[system]]\nname = \"Drift\"\ncrate = \"drift\"\n";
    let many: String = (0..=MAX_SYSTEMS)
        .map(|i| one.replace("Drift\"", &format!("Drift{i}\"")))
        .collect();
    let why = refused("block.toml", Some(&(DRIFT.to_owned() + &many)));
    assert!(
        why.contains(&format!("more than {MAX_SYSTEMS} `system`")),
        "{why}"
    );

    let parts: Vec<_> = (0..65).map(|i| format!("\"P{i}\"")).collect();
    let to = format!("[{}]", parts.join(", "));
    let why = refused_manifest("[\"Position\"]", &to);
    assert!(why.contains("names more than 64 parts"), "{why}");
}

fn after(mut game: Files, texts: &BTreeMap<String, Option<String>>) -> Files {
    for (name, text) in texts {
        match text {
            Some(text) => game.insert(name.clone(), text.clone()),
            None => game.remove(name),
        };
    }
    game
}

fn try_update(block: Files, game: &Files) -> Result<Update, NotUpdated> {
    let block = Block::from_files(block).unwrap();
    let sides: BTreeMap<String, Side> = BTreeMap::new();
    update(&block, &Game::new(game.clone()), &origin("new"), &sides)
}

fn next(changes: &[(&str, &str, &str)]) -> Files {
    let mut files = drift();
    for (name, from, to) in [("block.toml", "1.0.0", "1.1.0")].iter().chain(changes) {
        let text = files.get_mut(*name).unwrap();
        assert!(text.contains(from), "{name} has no {from:?}");
        *text = text.replacen(from, to, 1);
    }
    files
}

#[test]
fn an_update_merges_a_system_as_it_merges_a_document() {
    let mut game = after(game(), &plan(drift(), game()).unwrap());
    let lib = "systems/drift/src/lib.rs";
    game.insert(
        lib.into(),
        LIB.replace("pub struct", "/// Ours.\npub struct"),
    );
    let new = next(&[(lib, "#![no_std]", "#![no_std]\n#![forbid(unsafe_code)]")]);
    let done = try_update(new, &game).unwrap();
    let merged = done.plan.texts[lib].clone().unwrap();
    assert!(
        merged.contains("#![forbid(unsafe_code)]") && merged.contains("/// Ours."),
        "{merged}"
    );
}

/// Each side adds the same key on another line. Each `Cargo.toml` is fine, and the merge isn't TOML.
#[test]
fn a_merged_crate_must_still_be_one() {
    let mut game = after(game(), &plan(drift(), game()).unwrap());
    let cargo = "systems/drift/Cargo.toml";
    game.insert(
        cargo.into(),
        CARGO.replace("name = \"drift\"", "name = \"drift\"\npublish = false"),
    );
    let new = next(&[(
        cargo,
        "edition = \"2024\"",
        "edition = \"2024\"\npublish = true",
    )]);
    match try_update(new, &game) {
        Err(NotUpdated::Refused(why)) => {
            let why = why.to_string();
            assert!(
                why.starts_with(&format!("{cargo}: with this update it isn't TOML")),
                "{why}"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// The game's side adds build dependencies for one target, and the block's side only its version.
/// Each side alone is a crate that a block may have, but not the merge.
#[test]
fn a_merged_crate_still_runs_nothing_when_it_is_built() {
    let mut game = after(game(), &plan(drift(), game()).unwrap());
    let cargo = "systems/drift/Cargo.toml";
    game.insert(
        cargo.into(),
        format!("{CARGO}\n[target.'cfg(unix)'.build-dependencies]\ncc = \"1\"\n"),
    );
    let new = next(&[(cargo, "version = \"0.1.0\"", "version = \"0.2.0\"")]);
    match try_update(new, &game) {
        Err(NotUpdated::Refused(why)) => {
            let why = why.to_string();
            assert!(
                why.starts_with(&format!(
                    "{cargo}: with this update a system's crate has no build script"
                )),
                "{why}"
            );
        }
        other => panic!("{other:?}"),
    }
}

/// An empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    folder
}

/// On disk, the game's resources are in the way too, and a binary model doesn't stop the reading.
#[test]
fn a_game_on_disk_has_its_resources_read() {
    let root = folder("resources-on-disk");
    for (name, bytes) in [
        ("entities/vitals.yaml", VITALS.as_bytes()),
        ("shaders/drift.wgsl", b"theirs".as_slice()),
        ("models/figure.glb", &[0x67, 0x6c, 0x54, 0x46, 0xff, 0xfe]),
    ] {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let game = Game::read(&root).unwrap();
    let block = Block::from_files(drift()).unwrap();
    let why = add(&block, &game, &origin("old"), &Targets::default()).unwrap_err();
    assert_eq!(why.to_string(), "shaders/drift.wgsl is already there");

    fs::remove_file(root.join("shaders/drift.wgsl")).unwrap();
    let game = Game::read(&root).unwrap();
    let plan = add(&block, &game, &origin("old"), &Targets::default()).unwrap();
    game.write(&root, &plan).unwrap();
    assert_eq!(
        fs::read_to_string(root.join("shaders/drift.wgsl")).unwrap(),
        SHADER
    );
    assert_eq!(fs::read(root.join("models/figure.glb")).unwrap().len(), 6);
    let _ = fs::remove_dir_all(&root);
}

/// The game's side puts a build script under `[project]`, or takes `kepler-sdk` from elsewhere. An
/// update that merges either is refused, as an added block would be.
#[test]
fn a_merged_crate_keeps_the_games_sdk_and_no_build_script() {
    let cargo = "systems/drift/Cargo.toml";
    for (theirs, part) in [
        (
            CARGO.replacen(
                "[package]\nname",
                "[project]\nbuild = \"src/build.rs\"\nname",
                1,
            ),
            "with this update a system's crate has no build script",
        ),
        (
            CARGO.replacen(
                "{ workspace = true }",
                "{ git = \"https://example.org/other.git\" }",
                1,
            ),
            "with this update a system's crate depends on `kepler-sdk` only",
        ),
    ] {
        let mut game = after(game(), &plan(drift(), game()).unwrap());
        game.insert(cargo.into(), theirs);
        let new = next(&[(cargo, "version = \"0.1.0\"", "version = \"0.2.0\"")]);
        match try_update(new, &game) {
            Err(NotUpdated::Refused(why)) => {
                let why = why.to_string();
                assert!(why.starts_with(&format!("{cargo}: {part}")), "{why}");
            }
            other => panic!("{other:?}"),
        }
    }
}
