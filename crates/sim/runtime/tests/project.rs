//! Runs the neutral project in `tests/project`: one block, `drift`, whose system moves the resource
//! `drift.offset` by one each tick and by what players push and pull.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_project::Project;
use kepler_replay::{Game, Recorder, play};
use kepler_rollback::Pads;
use kepler_runtime::{Actions, Error, Runtime, Seats, Taker};
use kepler_script::{Engine, Script};
use kepler_server::{Player, Rules};

const SEED: u64 = 7;

fn source() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/project")
}

fn folder(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join("runtime")
        .join(name)
}

/// Its block's module is empty: the loader only needs it to be there.
fn loaded() -> Project {
    kepler_project::load(&source()).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// With the drift system as native code.
fn start(project: &Project) -> Runtime {
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(project, scripts, SEED).unwrap()
}

fn native() -> (Project, Runtime) {
    let project = loaded();
    let runtime = start(&project);
    (project, runtime)
}

fn push(player: u32, name: &str, value: f64) -> Actions {
    Actions {
        player,
        values: BTreeMap::from([(name.to_string(), value)]),
    }
}

fn offset(runtime: &Runtime) -> f64 {
    runtime.values("drift.offset").unwrap()[0]
}

/// Ticks, with inputs at some of them, and the hash after each tick.
fn run(runtime: &mut Runtime) -> Vec<u64> {
    let mut hashes = vec![];
    for tick in 0..40 {
        if tick % 7 == 3 {
            runtime.input(&push(0, "Push", 0.5)).unwrap();
        }
        if tick % 11 == 5 {
            runtime.input(&push(1, "Pull", 0.25)).unwrap();
        }
        runtime.tick().unwrap();
        hashes.push(runtime.world().hash().unwrap());
    }
    hashes
}

#[test]
fn a_block_system_runs_each_tick_in_the_projects_order() {
    let (_, mut runtime) = native();
    for _ in 0..10 {
        runtime.tick().unwrap();
    }
    assert_eq!(offset(&runtime), 10.0);
    runtime.input(&push(0, "Push", 0.5)).unwrap();
    runtime.input(&push(2, "Pull", 2.0)).unwrap();
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 9.5);
    // The actions were for one tick.
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 10.5);
    assert!(runtime.take_failures().is_empty());
}

#[test]
fn the_world_holds_the_scene() {
    let (project, runtime) = native();
    let placements: usize = project.game.scenes.iter().map(|s| s.placements.len()).sum();
    assert_eq!(placements, 2);
    assert_eq!(runtime.world().entity_count(), 2);
    assert_eq!(runtime.name(), "drift-field");
}

#[test]
fn an_input_must_be_an_action_of_the_project() {
    let (_, mut runtime) = native();
    let before = runtime.world().hash().unwrap();
    assert_eq!(
        runtime.input(&push(0, "Jump", 1.0)),
        Err(Error::NoAction("Jump".into()))
    );
    assert_eq!(
        runtime.input(&push(0, "Push", f64::NAN)),
        Err(Error::NotFinite("Push".into()))
    );
    assert_eq!(
        runtime.input(&push(16, "Push", 1.0)),
        Err(Error::NoPlayer(16))
    );
    assert_eq!(runtime.world().hash().unwrap(), before);
}

#[test]
fn a_block_without_its_script_or_system_is_refused() {
    let (project, _) = native();
    assert_eq!(
        Runtime::new(&project, BTreeMap::new(), SEED).err(),
        Some(Error::NoScript("drift".into()))
    );
    // A script of another block, which has other systems.
    let other = Script::native(kepler_example_motion::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (other, 1))]);
    assert_eq!(
        Runtime::new(&project, scripts, SEED).err(),
        Some(Error::NoSystem {
            block: "drift".into(),
            system: "Drift".into()
        })
    );
}

#[test]
fn a_run_replays_to_the_same_hashes() {
    let (project, runtime) = native();
    let header = runtime.header();
    let mut recorder = Recorder::new(runtime, header, 10);
    for tick in 0..60 {
        if tick % 9 == 2 {
            recorder.input(push(0, "Push", 1.5)).unwrap();
        }
        recorder.advance(1).unwrap();
    }
    let (replay, played) = recorder.finish().unwrap();
    assert_eq!(offset(&played), 60.0 + 1.5 * 7.0);
    assert!(replay.fits(&start(&project).header()).is_ok());
    let again = play(&replay, start(&project), || start(&project)).unwrap();
    assert_eq!(
        again.world().hash().unwrap(),
        played.world().hash().unwrap()
    );
}

#[test]
fn the_header_names_the_project_and_its_scripts() {
    let (project, runtime) = native();
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 2))]);
    let other_code = Runtime::new(&project, scripts, SEED).unwrap();
    assert_ne!(runtime.header().scripts, other_code.header().scripts);
    assert_eq!(runtime.header().content, start(&project).header().content);
    let mut renamed = project.clone();
    renamed.name = "another".into();
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    let renamed = Runtime::new(&renamed, scripts, SEED).unwrap();
    assert_ne!(runtime.header().content, renamed.header().content);
}

#[test]
fn pads_give_each_player_actions_and_junk_counts_as_nothing() {
    let (_, mut runtime) = native();
    let pad = |name: &str, value: f64| BTreeMap::from([(name.to_string(), value)]);
    runtime.pads(&[pad("Push", 2.0), pad("Pull", 0.5)]);
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 2.5);
    runtime.pads(&[pad("Jump", 9.0), pad("Push", f64::INFINITY)]);
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 3.5);
}

#[test]
fn roles_refuse_an_action_a_player_may_not_send() {
    let (project, _) = native();
    let mut seats = Seats::new(&project);
    assert_eq!(seats.join(Taker::Person), (0, Some("pilot")));
    // `pilot` has one seat.
    assert_eq!(seats.join(Taker::Agent), (1, Some("helper")));
    assert_eq!(seats.join(Taker::Person), (2, Some("helper")));
    assert_eq!(seats.role(2), Some("helper"));
    assert_eq!(seats.role(9), None);
    // A server takes the seats as its rules.
    let rules = |player: Player, input: &Actions| seats.allows(player.0, input);
    assert!(rules.allows(Player(0), &push(0, "Push", 1.0)));
    assert!(!rules.allows(Player(0), &push(0, "Pull", 1.0)));
    assert!(rules.allows(Player(1), &push(1, "Pull", 1.0)));
    assert!(!rules.allows(Player(1), &push(1, "Push", 1.0)));
    // Only for themselves.
    assert!(!rules.allows(Player(1), &push(0, "Push", 1.0)));
    // Who never joined sends nothing.
    assert!(!rules.allows(Player(5), &push(5, "Pull", 1.0)));
}

#[test]
fn a_role_with_no_seat_left_watches() {
    let (mut project, _) = native();
    project.roles.retain(|r| r.name == "pilot");
    let mut seats = Seats::new(&project);
    assert_eq!(seats.join(Taker::Person), (0, Some("pilot")));
    assert_eq!(seats.join(Taker::Person), (1, None));
    assert!(!seats.allows(
        1,
        &Actions {
            player: 1,
            values: BTreeMap::new()
        }
    ));
}

/// The playtest of #927: the block's crate is cooked, runs in the wasm sandbox, and gives the same
/// state as native code.
#[test]
fn a_cooked_block_runs_in_wasm_with_the_bits_of_native_code() {
    let cook = Cook::new(folder("build"), Store::new(folder("store")));
    let manifest = source().join("blocks/drift/systems/drift/Cargo.toml");
    let cooked = cook.cook(&manifest).unwrap();
    assert_eq!(cooked.names, ["Drift"]);
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let project = loaded();
    let script = Script::wasm(&Engine::new(), &code).unwrap();
    let hash = u64::from_le_bytes(cooked.hash.0[..8].try_into().unwrap());
    let scripts = BTreeMap::from([("drift".to_string(), (script, hash))]);
    let mut wasm = Runtime::new(&project, scripts, SEED).unwrap();

    let hashes = run(&mut wasm);
    assert!(wasm.take_failures().is_empty());
    assert_eq!(offset(&wasm), 40.0 + 0.5 * 6.0 - 0.25 * 4.0);
    assert_eq!(hashes, run(&mut start(&loaded())));
}

/// Systems for the tests below, as native code. Each test gives the drift block other systems.
mod systems {
    use kepler_sdk::{Access, System, Tick, component, resource};

    /// `x = 2 * x`.
    pub struct Double;
    impl System for Double {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.x")];
        fn run(tick: &mut Tick) {
            let x = tick.resource("t.x").first().copied().unwrap_or(1.0);
            tick.set_resource("t.x", &[x * 2.0]);
        }
    }

    /// `x = x + 1`.
    pub struct Add;
    impl System for Add {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.x")];
        fn run(tick: &mut Tick) {
            let x = tick.resource("t.x").first().copied().unwrap_or(1.0);
            tick.set_resource("t.x", &[x + 1.0]);
        }
    }

    /// Reads player 0's `Push`, whoever else sends.
    pub struct First;
    impl System for First {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.first")];
        fn run(tick: &mut Tick) {
            let push = tick.action(0, "Push");
            tick.set_resource("t.first", &[push]);
        }
    }

    /// `t.x` as a component.
    pub struct Each;
    impl System for Each {
        const READS: &'static [Access] = &[component("t.x")];
        const WRITES: &'static [Access] = &[];
        fn run(_: &mut Tick) {}
    }

    pub struct World;
    impl System for World {
        const READS: &'static [Access] = &[resource("world")];
        const WRITES: &'static [Access] = &[];
        fn run(_: &mut Tick) {}
    }

    pub struct Actions;
    impl System for Actions {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("runtime.actions")];
        fn run(_: &mut Tick) {}
    }

    pub struct Clock;
    impl System for Clock {
        const READS: &'static [Access] = &[component("ugas.clock")];
        const WRITES: &'static [Access] = &[];
        fn run(_: &mut Tick) {}
    }

    kepler_sdk::script! {
        system "Double" = Double;
        system "Add" = Add;
        system "First" = First;
        system "Each" = Each;
        system "World" = World;
        system "Actions" = Actions;
        system "Clock" = Clock;
    }
}

/// The project with the test systems in place of `Drift`, ticked in this order.
fn with_systems(tick: &[&str]) -> Result<Runtime, Error> {
    let mut project = loaded();
    project.blocks[0].systems = tick.iter().map(|s| (*s).to_string()).collect();
    project.tick = tick
        .iter()
        .map(|system| kepler_project::SystemRef {
            block: "drift".into(),
            system: (*system).into(),
        })
        .collect();
    let script = Script::native(systems::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(&project, scripts, SEED)
}

#[test]
fn the_header_holds_the_order_of_the_tick() {
    let mut double_first = with_systems(&["Double", "Add"]).unwrap();
    let mut add_first = with_systems(&["Add", "Double"]).unwrap();
    double_first.tick().unwrap();
    add_first.tick().unwrap();
    assert_ne!(
        double_first.values("t.x"),
        add_first.values("t.x"),
        "the order matters to the state"
    );
    assert_ne!(double_first.header(), add_first.header());
}

#[test]
fn a_part_the_world_has_or_of_two_kinds_is_refused() {
    let refused = |tick: &[&str]| with_systems(tick).err();
    assert_eq!(refused(&["World"]), Some(Error::Taken("world".into())));
    assert_eq!(
        refused(&["Actions"]),
        Some(Error::Taken("runtime.actions".into()))
    );
    assert_eq!(refused(&["Clock"]), Some(Error::Taken("ugas.clock".into())));
    assert_eq!(
        refused(&["Add", "Each"]),
        Some(Error::TwoKinds("t.x".into()))
    );
}

#[test]
fn a_player_who_sends_nothing_still_plays() {
    let mut runtime = with_systems(&["First"]).unwrap();
    runtime.input(&push(0, "Push", 2.0)).unwrap();
    runtime.input(&push(1, "Push", 1.0)).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.values("t.first"), Some(vec![2.0]));
    runtime.tick().unwrap();
    assert_eq!(runtime.values("t.first"), Some(vec![0.0]));
    // A pad for fewer players than before.
    runtime.pads(&[]);
    runtime.tick().unwrap();
    assert_eq!(runtime.values("t.first"), Some(vec![0.0]));
    assert!(runtime.take_failures().is_empty());
}

#[test]
fn players_past_the_most_watch() {
    let (project, _) = native();
    let mut seats = Seats::new(&project);
    for _ in 0..kepler_runtime::MAX_PLAYERS {
        assert!(seats.join(Taker::Person).1.is_some());
    }
    let (player, role) = seats.join(Taker::Person);
    assert_eq!((player, role), (kepler_runtime::MAX_PLAYERS, None));
    assert!(!seats.allows(player, &push(player, "Pull", 1.0)));
}
