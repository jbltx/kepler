//! The chase block in the testbed: walkers walk towards the nearest mark they perceive and stop
//! within reach. The test writes `chase_targets` itself, in place of a perception block.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use kepler_cook::{Cook, Store};
use kepler_ecs::{Entity, Part, World};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::{Engine, Script, Table};
use kepler_ugas::{EffectId, EffectSpec, apply_from_world};

const SEED: u64 = 7;
/// The default `ChaseSpeed` and `ChaseReach` of the block.
const SPEED: f64 = 3.0;
const REACH: f64 = 1.5;

fn here() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn copy(from: &Path, to: &Path) {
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
fn project(test: &str) -> Project {
    kepler_project::load(&folder(test)).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The folder of [`project`].
fn folder(test: &str) -> PathBuf {
    let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("testbed")
        .join(test);
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    fs::copy(here().join("project.toml"), root.join("project.toml")).unwrap();
    copy(&here().join("entities"), &root.join("entities"));
    copy(&here().join("../chase"), &root.join("blocks/chase"));
    root
}

/// Makes `root` a Cargo workspace of its own with the blocks' crates, as a game that adds the block
/// has one: it gives `kepler-sdk` and lints, and nothing of the engine's workspace.
fn workspace(root: &Path) {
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

fn start(script: Script, test: &str) -> Runtime {
    let scripts = BTreeMap::from([("chase".to_string(), (script, 1))]);
    Runtime::new(&project(test), scripts, SEED).unwrap()
}

fn native(test: &str) -> Runtime {
    start(Script::native(kepler_block_chase::SCRIPT).unwrap(), test)
}

fn entity(runtime: &Runtime, instance: &str) -> Entity {
    runtime.entity(instance).unwrap()
}

fn number(entity: Entity) -> f64 {
    let bits = entity.to_bits();
    assert!(bits < 1 << 53);
    bits as f64
}

fn perceive(runtime: &mut Runtime, who: &str, whom: &[&str]) {
    let who = entity(runtime, who);
    let whom = whom.iter().map(|w| number(entity(runtime, w))).collect();
    perceive_numbers(runtime.world_mut(), who, whom);
}

fn perceive_numbers(world: &mut World, who: Entity, numbers: Vec<f64>) {
    world
        .part_mut::<Table>("chase_targets")
        .insert(who, numbers);
}

fn component(runtime: &Runtime, name: &str, who: &str) -> Option<Vec<f64>> {
    let who = entity(runtime, who);
    let table = runtime.world().part::<Table>(name);
    table.get(who).map(<[f64]>::to_vec)
}

/// Where the body is, on the ground: `[x, z]`.
fn at(runtime: &Runtime, who: &str) -> [f64; 2] {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let p = physics.transform(entity(runtime, who)).unwrap().position;
    [f64::from(p.x), f64::from(p.z)]
}

fn apart(runtime: &Runtime, a: &str, b: &str) -> f64 {
    let ([ax, az], [bx, bz]) = (at(runtime, a), at(runtime, b));
    ((ax - bx).powi(2) + (az - bz).powi(2)).sqrt()
}

fn seconds(runtime: &mut Runtime, seconds: u32) {
    for _ in 0..seconds * 60 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
}

fn down(runtime: &mut Runtime, who: &str) {
    let who = entity(runtime, who);
    let spec = EffectSpec::new(EffectId::of("Down"));
    apply_from_world(runtime.world_mut(), who, spec).unwrap();
}

#[test]
fn walks_to_the_nearest_it_perceives_and_stops_within_reach() {
    let mut runtime = native("nearest");
    // mark-1 is 8 m away, mark-2 6 m.
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    seconds(&mut runtime, 1);
    let [x, z] = at(&runtime, "walker-1");
    assert!(x.abs() < 0.01, "{x}");
    // About its speed, less what the floor takes.
    assert!((SPEED * 0.9..=SPEED + 0.05).contains(&z), "{z}");
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);

    seconds(&mut runtime, 2);
    let left = apart(&runtime, "walker-1", "mark-2");
    assert!((REACH - 0.05..=REACH).contains(&left), "{left}");
    let mark = number(entity(&runtime, "mark-2"));
    assert_eq!(
        component(&runtime, "chase_reached", "walker-1"),
        Some(vec![mark])
    );
    let facing = component(&runtime, "chase_facing", "walker-1").unwrap();
    assert!(
        facing[0].abs() < 0.01 && (facing[1] - 1.0).abs() < 0.01,
        "{facing:?}"
    );

    // It stays there.
    seconds(&mut runtime, 1);
    let later = apart(&runtime, "walker-1", "mark-2");
    assert!((later - left).abs() < 0.02, "{left} then {later}");
}

#[test]
fn who_perceives_nobody_stands_and_who_has_no_targets_is_left_alone() {
    let mut runtime = native("nobody");
    perceive(&mut runtime, "walker-1", &[]);
    seconds(&mut runtime, 1);
    assert!(apart(&runtime, "walker-1", "mark-1") > 7.99);
    assert_eq!(component(&runtime, "chase_facing", "walker-1"), None);
    // walker-2 has no `chase_targets`: the block doesn't touch it.
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);
}

#[test]
fn the_dead_are_not_chased_and_do_not_chase() {
    let mut runtime = native("dead");
    perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
    down(&mut runtime, "mark-2");
    seconds(&mut runtime, 4);
    let left = apart(&runtime, "walker-1", "mark-1");
    assert!((REACH - 0.05..=REACH).contains(&left), "{left}");

    perceive(&mut runtime, "walker-2", &["mark-1"]);
    down(&mut runtime, "walker-2");
    seconds(&mut runtime, 1);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
}

#[test]
fn losing_sight_of_whom_it_reached_ends_the_reach() {
    let mut runtime = native("lost");
    perceive(&mut runtime, "walker-1", &["mark-2"]);
    seconds(&mut runtime, 3);
    assert!(component(&runtime, "chase_reached", "walker-1").is_some());

    perceive(&mut runtime, "walker-1", &[]);
    seconds(&mut runtime, 1);
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);

    perceive(&mut runtime, "walker-1", &["mark-2"]);
    seconds(&mut runtime, 1);
    assert!(component(&runtime, "chase_reached", "walker-1").is_some());
    let who = entity(&runtime, "walker-1");
    runtime
        .world_mut()
        .part_mut::<Table>("chase_targets")
        .despawn(who);
    seconds(&mut runtime, 1);
    assert_eq!(component(&runtime, "chase_reached", "walker-1"), None);
}

#[test]
fn numbers_that_are_no_entity_are_skipped() {
    let mut runtime = native("numbers");
    let (walker, one, two) = (
        entity(&runtime, "walker-2"),
        entity(&runtime, "mark-1"),
        entity(&runtime, "mark-2"),
    );
    // No number is an entity but itself: it goes to nobody.
    let wrong = vec![-1.0, 0.5, f64::MAX, number(walker)];
    perceive_numbers(runtime.world_mut(), walker, wrong.clone());
    seconds(&mut runtime, 1);
    assert!((at(&runtime, "walker-2")[1] + 10.0).abs() < 0.01);

    let mut with = wrong;
    with.extend([number(two), number(one)]);
    perceive_numbers(runtime.world_mut(), walker, with);
    runtime.tick().unwrap();
    let facing = component(&runtime, "chase_facing", "walker-2").unwrap();
    // From (0, -10), mark-1 at (8, 0) is nearer than mark-2 at (0, 6).
    let length = 164_f64.sqrt();
    let towards = [8.0 / length, 10.0 / length];
    let off = (facing[0] - towards[0]).abs() + (facing[1] - towards[1]).abs();
    assert!(off < 0.01, "{facing:?}");
}

#[test]
fn whom_it_stands_right_under_it_reaches_and_keeps_its_facing() {
    let mut runtime = native("under");
    perceive(&mut runtime, "walker-2", &["lamp"]);
    seconds(&mut runtime, 1);
    let lamp = number(entity(&runtime, "lamp"));
    assert_eq!(
        component(&runtime, "chase_reached", "walker-2"),
        Some(vec![lamp])
    );
    // There was no way to turn to.
    assert_eq!(component(&runtime, "chase_facing", "walker-2"), None);
    let [x, z] = at(&runtime, "walker-2");
    assert!(x.abs() < 0.01 && (z + 10.0).abs() < 0.01, "{x}, {z}");
}

/// The block's crate cooked to wasm gives the bits of the native one.
#[test]
fn wasm_and_native_agree() {
    let store = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("testbed-cook");
    let cook = Cook::new(store.join("build"), Store::new(store.join("store")));
    // The copy that the project holds, in the project's workspace, not the engine's.
    let root = folder("agree-cook");
    workspace(&root);
    let manifest = root.join("blocks/chase/systems/chase/Cargo.toml");
    let cooked = cook.cook(&manifest).unwrap();
    assert_eq!(cooked.names, ["Chase"]);
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let wasm = Script::wasm(&Engine::new(), &code).unwrap();

    let play = |mut runtime: Runtime| {
        perceive(&mut runtime, "walker-1", &["mark-1", "mark-2"]);
        perceive(&mut runtime, "walker-2", &["mark-1"]);
        (0..240)
            .map(|_| {
                runtime.tick().unwrap();
                runtime.world().hash().unwrap()
            })
            .collect::<Vec<_>>()
    };
    let native = play(native("agree-native"));
    let wasm = play(start(wasm, "agree-wasm"));
    assert_eq!(native, wasm);
}
