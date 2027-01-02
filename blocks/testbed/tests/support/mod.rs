//! What the tests of each block share: the testbed with a copy of the blocks, as a game that adds
//! them has one, and ways to look at it.
#![allow(dead_code)] // each test file uses a part of it

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kepler_cook::{Cook, Store};
use kepler_ecs::{Entity, World};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::{Engine, Script, Table};
use kepler_ugas::{EffectId, EffectSpec, apply_from_world};

pub const SEED: u64 = 7;
/// The blocks that the testbed's `project.toml` adds.
const BLOCKS: [&str; 9] = [
    "chase",
    "hits",
    "lane",
    "minds",
    "moves",
    "perception",
    "reach",
    "rounds",
    "walk",
];

pub fn here() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

pub fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

/// The testbed with a copy of the block, as a game that adds it has one: in a folder of the test's
/// own, so that tests that run at once don't meet.
pub fn project(test: &str) -> Project {
    kepler_project::load(&folder(test)).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The folder of [`project`].
pub fn folder(test: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("testbed")
        .join(test);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::copy(here().join("project.toml"), root.join("project.toml")).unwrap();
    copy(&here().join("entities"), &root.join("entities"));
    for block in BLOCKS {
        copy(
            &here().join("..").join(block),
            &root.join("blocks").join(block),
        );
    }
    root
}

/// Makes `root` a Cargo workspace of its own with the blocks' crates, as a game that adds the block
/// has one: it gives `kepler-sdk` and lints, and nothing of the engine's workspace.
pub fn workspace(root: &Path) {
    let sdk = fs::canonicalize(here().join("../../sdk")).unwrap();
    let text = format!(
        "[workspace]\nmembers = [\"blocks/*/systems/*\"]\nresolver = \"3\"\n\n\
         [workspace.dependencies]\nkepler-sdk = {{ path = {sdk:?} }}\n\n\
         [workspace.lints.rust]\n"
    );
    fs::write(root.join("Cargo.toml"), text).unwrap();
    // The engine's versions, less the crates that the blocks don't need.
    fs::copy(here().join("../../Cargo.lock"), root.join("Cargo.lock")).unwrap();
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--offline"])
        .current_dir(root)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{text}");
}

/// The testbed with each block's code native, but `block`'s from `script`.
pub fn start_with(block: &str, script: Script, test: &str) -> Runtime {
    let mut scripts = natives();
    scripts.insert(block.to_string(), (script, 1));
    Runtime::new(&project(test), scripts, SEED).unwrap()
}

/// The script of each block, as native code.
pub fn natives() -> BTreeMap<String, (Script, u64)> {
    BTreeMap::from([
        ("chase", kepler_block_chase::SCRIPT),
        ("hits", kepler_block_hits::SCRIPT),
        ("lane", kepler_block_lane::SCRIPT),
        ("minds", kepler_block_minds::SCRIPT),
        ("moves", kepler_block_moves::SCRIPT),
        ("perception", kepler_block_perception::SCRIPT),
        ("reach", kepler_block_reach::SCRIPT),
        ("rounds", kepler_block_rounds::SCRIPT),
        ("walk", kepler_block_walk::SCRIPT),
    ])
    .into_iter()
    .map(|(name, code)| (name.to_string(), (Script::native(code).unwrap(), 1)))
    .collect()
}

/// The testbed with each block's code native.
pub fn native(test: &str) -> Runtime {
    start_with(
        "chase",
        Script::native(kepler_block_chase::SCRIPT).unwrap(),
        test,
    )
}

/// `block`'s crate, as the project holds it, cooked to wasm in the project's own workspace. Its
/// systems are `names`.
pub fn cooked(block: &str, names: &[&str], test: &str) -> Script {
    let store = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("testbed-cook");
    let cook = Cook::new(store.join("build"), Store::new(store.join("store")));
    let root = folder(test);
    workspace(&root);
    let manifest = root.join(format!("blocks/{block}/systems/{block}/Cargo.toml"));
    let cooked = cook.cook(&manifest).unwrap();
    assert_eq!(cooked.names, names);
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    Script::wasm(&Engine::new(), &code).unwrap()
}

pub fn entity(runtime: &Runtime, instance: &str) -> Entity {
    runtime.entity(instance).unwrap()
}

pub fn number(entity: Entity) -> f64 {
    let bits = entity.to_bits();
    assert!(bits < 1 << 53);
    bits as f64
}

pub fn perceive(runtime: &mut Runtime, who: &str, whom: &[&str]) {
    let who = entity(runtime, who);
    let whom = whom.iter().map(|w| number(entity(runtime, w))).collect();
    perceive_numbers(runtime.world_mut(), who, whom);
}

pub fn perceive_numbers(world: &mut World, who: Entity, numbers: Vec<f64>) {
    world
        .part_mut::<Table>("chase_targets")
        .insert(who, numbers);
}

pub fn component(runtime: &Runtime, name: &str, who: &str) -> Option<Vec<f64>> {
    let who = entity(runtime, who);
    let table = runtime.world().part::<Table>(name);
    table.get(who).map(<[f64]>::to_vec)
}

/// Where the body is, on the ground: `[x, z]`.
pub fn at(runtime: &Runtime, who: &str) -> [f64; 2] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let p = physics.transform(entity(runtime, who)).unwrap().position;
    [f64::from(p.x), f64::from(p.z)]
}

pub fn apart(runtime: &Runtime, a: &str, b: &str) -> f64 {
    let ([ax, az], [bx, bz]) = (at(runtime, a), at(runtime, b));
    ((ax - bx).powi(2) + (az - bz).powi(2)).sqrt()
}

pub fn seconds(runtime: &mut Runtime, seconds: u32) {
    for _ in 0..seconds * 60 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

pub fn down(runtime: &mut Runtime, who: &str) {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of("Down"));
    apply_from_world(runtime.world_mut(), who, spec).unwrap();
}
