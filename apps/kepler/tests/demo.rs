//! The acceptance demo of M1, with scripted agents: `games/arena/DEMO.md` is the same with people.
//!
//! Two agents author arena at once through a real hub, over MCP as Claude Code does. One tunes the
//! fireball, the other adds lava. They conflict on purpose, settle it, and both changes merge. Then
//! the merged game is recorded and checked natively and as wasm32, and the state hashes are equal.

mod support;

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use serde_json::{Value, json};
use support::{
    ARENA, Project,
    mcp::{Client, revision},
};

const SCENE: &str = "entities/arena_scene.yaml";
const CURVE: &str = "entities/damage_by_level_curve.yaml";
const HEALTH: &str = "entities/arena_scene.yaml#/placements/1/attributeOverrides/Health";
const DAMAGE: &str = "entities/damage_by_level_curve.yaml#/points/0/out";
const REGIONS: &str = "entities/arena_scene.yaml#/regions/-";
const CAST: &str = "playtests/cast-fireball.json";

/// Calls a function of `arena_replay.wasm` with the documents and a file, and prints its answer.
const NODE: &str = r#"
const fs = require("fs");
const [, module, name, documents, file] = process.argv;
WebAssembly.instantiate(fs.readFileSync(module)).then(({ instance }) => {
    const wasm = instance.exports;
    const put = (bytes) => {
        const at = wasm.alloc(bytes.length);
        new Uint8Array(wasm.memory.buffer, at, bytes.length).set(bytes);
        return at;
    };
    const [a, b] = [fs.readFileSync(documents), fs.readFileSync(file)];
    const answer = BigInt.asUintN(64, wasm[name](put(a), a.length, put(b), b.length));
    const at = Number(answer >> 32n), length = Number(answer & 0xffffffffn);
    process.stdout.write(Buffer.from(wasm.memory.buffer, at, length));
});
"#;

/// Arena as in the demo of M1, with its own `.kepler/hub.json`.
fn arena() -> Project {
    let project = Project::arena_of_m1();
    let config = fs::read(ARENA.join(".kepler/hub.json")).unwrap();
    fs::write(project.root.join(".kepler/hub.json"), config).unwrap();
    project
}

fn set(path: &str, value: impl Into<Value>) -> Value {
    json!({ "do": "set", "path": path, "value": value.into() })
}

fn edit(agent: &mut Client, base: u64, changes: Value, why: &str) -> String {
    agent.ok(
        "edit",
        json!({ "base": base, "changes": changes, "why": why }),
    )
}

fn workspace(agent: &mut Client, what: &str, why: &str) -> (bool, String) {
    let arguments = if what == "submit" {
        json!({ "do": what, "why": why })
    } else {
        json!({ "do": what })
    };
    agent.call("workspace", arguments)
}

/// The goblin's Health in each `expect` of arena's playtest that casts.
fn expected_goblin(health: [i64; 3]) -> Value {
    let steps = [2, 12, 23];
    let paths = steps.map(|step| format!("{CAST}#/steps/{step}/attributes/Health"));
    Value::from_iter(paths.iter().zip(health).map(|(path, h)| set(path, h)))
}

#[test]
fn two_agents_author_arena_and_its_replay_is_the_same_natively_and_as_wasm() {
    let project = arena();
    let hub = project.serve();
    let mut fire = Client::started(&project, "fire");
    let mut lava = Client::started(&project, "lava");
    let base = revision(&fire.ok("read", json!({ "paths": [HEALTH, DAMAGE] })));
    for agent in [&mut fire, &mut lava] {
        let (failed, text) = workspace(agent, "fork", "");
        assert!(!failed, "{text}");
    }

    // Fire makes the fireball stronger, and the goblin so that it takes two.
    let hers = json!([set(DAMAGE, 40), set(HEALTH, 70)]);
    edit(&mut fire, base, hers, "two fireballs for a goblin");
    // Arena's own playtest still has the old numbers, so nothing merges.
    let (failed, refused) = workspace(&mut fire, "submit", "a stronger fireball");
    assert!(failed, "{refused}");
    let first = format!("{CAST}#/steps/2/attributes/Health");
    assert!(refused.contains(&first), "{refused}");
    assert!(refused.contains("the playtest expects 60"), "{refused}");
    // She means it, so she changes them in the same workspace.
    edit(
        &mut fire,
        base,
        expected_goblin([70, 30, 30]),
        "the new numbers",
    );

    // Lava adds lava on the left, and a goblin that lasts.
    let region = json!({
        "name": "LavaLeft", "shape": "Sphere", "origin": [-8, 0, 0], "radius": 3,
        "appliedEffects": ["LavaBurnEffect"], "grantedTags": ["Zone.Hazard.Fire"],
    });
    let his = json!([{ "do": "insert", "path": REGIONS, "value": region }, set(HEALTH, 100)]);
    edit(&mut lava, base, his, "a second lava");

    // Fire is first. Lava gets the conflict, and nothing of his merges.
    let (failed, merged) = workspace(&mut fire, "submit", "a stronger fireball");
    assert!(!failed, "{merged}");
    let (failed, conflict) = workspace(&mut lava, "submit", "lava on the left");
    assert!(failed, "{conflict}");
    let now = format!(r#""{HEALTH}" is now 70"#);
    assert!(
        conflict.contains(&now) && conflict.contains("by fire"),
        "{conflict}"
    );
    assert!(!project.text(SCENE).contains("LavaLeft"));
    // He takes her goblin, and both changes merge.
    let settled = json!([set(HEALTH, 70)]);
    edit(&mut lava, revision(&conflict), settled, "her goblin");
    let (failed, merged) = workspace(&mut lava, "submit", "lava on the left");
    assert!(!failed, "{merged}");
    drop(hub);
    let scene = project.text(SCENE);
    assert!(scene.contains("LavaLeft") && scene.contains("Health: 70"));
    assert!(project.text(CURVE).contains("out: 40"));

    // The merged game: a fireball takes 40, and the hero burns in the new lava.
    let folder = project.root.join("played");
    fs::create_dir(&folder).unwrap();
    let script = folder.join("demo.json");
    let steps = json!({ "steps": [
        { "set": { "Mouse.LeftButton": 1 } },
        { "advance": 0.1 },
        { "set": { "Mouse.LeftButton": 0 } },
        { "advance": 0.6 },
        { "expect": "goblin-1", "attributes": { "Health": 30 } },
        { "set": { "Key.A": 1 } },
        { "advance": 1.5 },
        { "expect": "player-1", "tags": ["State.Debuff.Burning"] },
    ] });
    fs::write(&script, steps.to_string()).unwrap();
    let entities = project.root.join("entities");
    let native = folder.join("native.replay");
    kepler(&[
        "play".as_ref(),
        "--script".as_ref(),
        script.as_os_str(),
        "--game".as_ref(),
        "arena".as_ref(),
        "--documents".as_ref(),
        entities.as_os_str(),
        "--out".as_ref(),
        native.as_os_str(),
    ]);
    let checked_natively = check(&native, &entities);

    // As wasm32, with the documents as they merged.
    let module = wasm();
    let documents = folder.join("documents.json");
    fs::write(&documents, texts(&entities).to_string()).unwrap();
    let run = |name: &str, file: &Path| -> Value {
        let output = Command::new("node")
            .args(["-e", NODE, "--"])
            .args([module.as_os_str(), name.as_ref(), documents.as_os_str()])
            .arg(file)
            .output()
            .expect("Node, to run wasm");
        serde_json::from_slice(&ok(output)).unwrap()
    };
    let checked_as_wasm = run("check", &native);
    assert_eq!(checked_as_wasm["hash"], checked_natively["hash"]);
    assert_eq!(checked_as_wasm["ticks"], checked_natively["ticks"][1]);

    // And the other way: wasm records the same run, to the byte.
    let recorded = run("record", &script);
    let bytes: Vec<u8> = serde_json::from_value(recorded.clone()).expect("a replay");
    assert_eq!(bytes, fs::read(&native).unwrap(), "{recorded}");
    let from_wasm = folder.join("wasm.replay");
    fs::write(&from_wasm, bytes).unwrap();
    assert_eq!(check(&from_wasm, &entities), checked_natively);

    // A script that isn't a playtest is an answer too, not a trap.
    let empty = folder.join("empty.json");
    fs::write(&empty, "{}").unwrap();
    let error = run("record", &empty);
    assert_eq!(
        error,
        json!({ "error": "the script has no array of steps" })
    );
}

fn ok(output: Output) -> Vec<u8> {
    let err = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{err}");
    output.stdout
}

fn kepler(args: &[&std::ffi::OsStr]) -> Vec<u8> {
    let output = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .output()
        .unwrap();
    ok(output)
}

/// `kepler replay check`, which answers the last state hash.
fn check(replay: &Path, documents: &Path) -> Value {
    let args = ["replay".as_ref(), "check".as_ref(), replay.as_os_str()];
    let rest = [
        "--documents".as_ref(),
        documents.as_os_str(),
        "--json".as_ref(),
    ];
    let answer: Value = serde_json::from_slice(&kepler(&[&args[..], &rest].concat())).unwrap();
    assert_eq!(answer["same"], true, "{answer}");
    answer
}

/// The files of a folder, by name.
fn texts(folder: &Path) -> Value {
    let files = fs::read_dir(folder).unwrap().map(|file| {
        let path = file.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        (name, fs::read_to_string(&path).unwrap())
    });
    json!(files.collect::<BTreeMap<_, _>>())
}

/// Builds `games/arena/examples/arena_replay.rs` for wasm32, in a folder of its own: the cargo that
/// runs this test can hold the lock of the usual one.
fn wasm() -> PathBuf {
    let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("demo");
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(&*ARENA)
        .args(["build", "--quiet", "--locked", "-p", "kepler-arena"])
        .args([
            "--example",
            "arena_replay",
            "--target",
            "wasm32-unknown-unknown",
        ])
        .arg("--target-dir")
        .arg(&folder)
        .env("WASI_SDK_PATH", wasi_sdk(&folder));
    ok(cargo.output().unwrap());
    folder.join("wasm32-unknown-unknown/debug/examples/arena_replay.wasm")
}

/// Jolt is C++, and this compiles it for wasm32. `cargo xtask tools` downloads it once for all
/// checkouts of this machine.
fn wasi_sdk(folder: &Path) -> PathBuf {
    if let Some(path) = std::env::var_os("WASI_SDK_PATH") {
        return path.into();
    }
    let mut cargo = Command::new(env!("CARGO"));
    cargo
        .current_dir(&*ARENA)
        .args(["run", "--quiet", "--locked", "-p", "xtask", "--target-dir"])
        .arg(folder.join("xtask"))
        .args(["--", "tools"]);
    let path = String::from_utf8(ok(cargo.output().unwrap())).unwrap();
    PathBuf::from(path.trim())
}
