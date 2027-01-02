//! The example of #942, `sdk/examples/nearest`, in the neutral project of `tests/nearest`: seekers
//! roll toward the nearest body that they see. Cooked for the wasm sandbox, it gives the state
//! hashes of native code.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_physics::Physics;
use kepler_project::Project;
use kepler_replay::Game;
use kepler_runtime::Runtime;
use kepler_script::{Engine, Script};

const SEED: u64 = 5;
const TICKS: usize = 90;

fn project() -> Project {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/nearest");
    kepler_project::load(&source).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

fn start(script: Script, hash: u64) -> Runtime {
    let scripts = BTreeMap::from([("nearest".to_string(), (script, hash))]);
    Runtime::new(&project(), scripts, SEED).unwrap()
}

/// The hash after each tick.
fn run(runtime: &mut Runtime) -> Vec<u64> {
    let mut hashes = vec![];
    for _ in 0..TICKS {
        runtime.tick().unwrap();
        hashes.push(runtime.world().hash().unwrap());
    }
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    hashes
}

fn at(runtime: &Runtime, instance: &str) -> [f32; 3] {
    let entity = runtime.entity(instance).unwrap();
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let p = physics.transform(entity).unwrap().position;
    [p.x, p.y, p.z]
}

#[test]
fn seekers_roll_toward_the_nearest_body_they_see() {
    let mut runtime = start(Script::native(kepler_example_nearest::SCRIPT).unwrap(), 1);
    run(&mut runtime);
    // The hidden body is nearer, but behind the wall: the first rolls toward the one it sees.
    let [x, _, z] = at(&runtime, "first");
    assert!(x > 2.0 && z.abs() < 0.1, "first at {x}, {z}");
    // The second sees both, and rolls toward the nearer.
    let [x, _, z] = at(&runtime, "second");
    assert!(z < 9.0 && x < -0.5, "second at {x}, {z}");
    // Who isn't a seeker stays.
    let [x, _, _] = at(&runtime, "hidden");
    assert!((x + 5.0).abs() < 0.01, "hidden at {x}");
}

#[test]
fn the_cooked_example_gives_the_bits_of_native_code() {
    let folder = |name: &str| {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("nearest")
            .join(name)
    };
    let cook = Cook::new(folder("build"), Store::new(folder("store")));
    let manifest =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../sdk/examples/nearest/Cargo.toml");
    let cooked = cook.cook(&manifest).unwrap();
    assert_eq!(cooked.names, ["Nearest"]);
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let hash = u64::from_le_bytes(cooked.hash.0[..8].try_into().unwrap());
    let wasm = Script::wasm(&Engine::new(), &code).unwrap();
    let native = Script::native(kepler_example_nearest::SCRIPT).unwrap();
    assert_eq!(run(&mut start(wasm, hash)), run(&mut start(native, hash)));
}
