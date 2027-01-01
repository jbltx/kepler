//! Runs the neutral project in `tests/abilities`: the input actions of player 0 activate the
//! abilities granted with them on the entity with their `playerIndex`, and on no other. Where a
//! role `controls` an entity, input goes by the role that a player holds instead.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_project::{Project, Role, Step};
use kepler_replay::{Game, Recorder, play};
use kepler_runtime::{Actions, Runtime};
use kepler_script::{Engine, Script};
use kepler_ugas::AttributeId;

const SEED: u64 = 11;

fn source(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join(name)
}

fn load(name: &str) -> Project {
    kepler_project::load(&source(name)).unwrap_or_else(|problems| panic!("{problems:#?}"))
}

/// The abilities project with the drift block of `tests/project` after UGAS, so that a script runs
/// in the same tick as the abilities.
fn project() -> Project {
    let mut project = load("abilities");
    let drift = load("project");
    project.blocks = drift.blocks;
    project.tick = drift.tick;
    project.order.push(Step::System(0));
    project
}

fn native(project: &Project) -> Runtime {
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    Runtime::new(project, scripts, SEED).unwrap()
}

fn press(player: u32, names: &[&str]) -> Actions {
    Actions {
        player,
        values: names.iter().map(|name| (name.to_string(), 1.0)).collect(),
    }
}

fn count(runtime: &Runtime, instance: &str, attribute: &str) -> f64 {
    let entity = runtime.entity(instance).unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    view.current(AttributeId::of(attribute)).unwrap()
}

fn counts(runtime: &Runtime, instance: &str) -> [f64; 4] {
    ["Energy", "Zaps", "Hums", "Lets"].map(|a| count(runtime, instance, a))
}

/// What player 0 presses at each tick: `Zap` pressed and let go, pressed again within the cooldown,
/// and held for longer than the cooldown; `Hum` held for 3 ticks; `Let` pressed for 2 ticks and let go; a `Tap`; and `Zap`
/// pressed by player 1, who controls nothing.
fn script(tick: u32) -> Vec<Actions> {
    match tick {
        1 | 3 => vec![press(0, &["Zap"])],
        20..=29 => vec![press(0, &["Zap"])],
        30..=32 => vec![press(0, &["Hum"])],
        40 | 41 => vec![press(0, &["Let"])],
        50 => vec![press(0, &["Tap"])],
        60 => vec![press(1, &["Zap"])],
        70 => vec![press(0, &["Zap", "Hum", "Let"])],
        _ => vec![],
    }
}

fn run(runtime: &mut Runtime) -> Vec<u64> {
    let mut hashes = vec![];
    for tick in 0..80 {
        for input in script(tick) {
            runtime.input(&input).unwrap();
        }
        runtime.tick().unwrap();
        hashes.push(runtime.world().hash().unwrap());
    }
    hashes
}

#[test]
fn a_press_activates_the_abilities_granted_with_its_action() {
    let mut runtime = native(&project());
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    // The cost is paid, the ability ran, and its cooldown holds a second press.
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
    runtime.tick().unwrap();
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
    // Nobody controls the other entity.
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
}

#[test]
fn pressed_released_and_held_follow_the_trigger_of_the_action() {
    let mut runtime = native(&project());
    let mut at = BTreeMap::new();
    for tick in 0..80 {
        for input in script(tick) {
            runtime.input(&input).unwrap();
        }
        runtime.tick().unwrap();
        at.insert(tick, counts(&runtime, "mine"));
    }
    // Two presses within the cooldown of 0.1 s: one zap.
    assert_eq!(at[&3], [2.0, 1.0, 0.0, 0.0]);
    // A press held for 10 ticks, past the cooldown, is one press.
    assert_eq!(at[&29], [1.0, 2.0, 0.0, 0.0]);
    // `WhileHeld` runs at each tick that the action is on.
    assert_eq!(at[&29][2], 0.0);
    assert_eq!(at[&32][2], 3.0);
    // `OnReleased` runs at the tick after the last one that sent it.
    assert_eq!(at[&41][3], 0.0);
    assert_eq!(at[&42][3], 1.0);
    // A tap isn't timed yet, and player 1 controls nothing.
    assert_eq!(at[&69], [1.0, 2.0, 3.0, 1.0]);
    // Three actions in one tick: the last zap and one hum, then the release.
    assert_eq!(at[&70], [0.0, 3.0, 4.0, 1.0]);
    assert_eq!(at[&79], [0.0, 3.0, 4.0, 2.0]);
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
    assert!(runtime.take_failures().is_empty());
}

#[test]
fn a_replay_of_the_inputs_gives_the_same_hashes() {
    let project = project();
    let runtime = native(&project);
    let header = runtime.header();
    let mut recorder = Recorder::new(runtime, header, 10);
    let mut hashes = vec![];
    for tick in 0..80 {
        for input in script(tick) {
            recorder.input(input).unwrap();
        }
        recorder.advance(1).unwrap();
        hashes.push(recorder.game().world().hash().unwrap());
    }
    let (replay, played) = recorder.finish().unwrap();
    assert_eq!(counts(&played, "mine"), [0.0, 3.0, 4.0, 2.0]);
    let again = play(&replay, native(&project), || native(&project)).unwrap();
    assert_eq!(
        again.world().hash().unwrap(),
        played.world().hash().unwrap()
    );
    assert_eq!(hashes, run(&mut native(&project)));
}

/// The block runs in the wasm sandbox, in the same ticks as the abilities, with the bits of native
/// code.
#[test]
fn abilities_bound_to_input_give_the_same_hashes_with_a_wasm_block() {
    let folder = |name: &str| {
        PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join("runtime")
            .join(name)
    };
    let cook = Cook::new(folder("build"), Store::new(folder("store")));
    let manifest = source("project").join("blocks/drift/systems/drift/Cargo.toml");
    let cooked = cook.cook(&manifest).unwrap();
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let script = Script::wasm(&Engine::new(), &code).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    let project = project();
    let mut wasm = Runtime::new(&project, scripts, SEED).unwrap();
    let hashes = run(&mut wasm);
    assert!(wasm.take_failures().is_empty());
    assert_eq!(counts(&wasm, "mine"), [0.0, 3.0, 4.0, 2.0]);
    assert_eq!(hashes, run(&mut native(&project)));
}

/// The abilities project where a role `controls` the entity `mine`, which has no `playerIndex`,
/// and `free` has the `playerIndex` of player 0: the role wins.
fn by_role() -> Project {
    let mut project = project();
    for placement in &mut project.game.scenes[0].placements {
        placement.player = match placement.instance.as_deref() {
            Some("free") => Some(0),
            _ => None,
        };
    }
    project.roles = vec![
        Role {
            name: "pilot".into(),
            seats: Some(1),
            people: true,
            agents: true,
            sets: vec![],
            actions: vec!["Zap".into()],
            controls: vec!["mine".into()],
        },
        Role {
            name: "watcher".into(),
            seats: None,
            people: true,
            agents: true,
            sets: vec![],
            actions: vec![],
            controls: vec![],
        },
    ];
    project
}

#[test]
fn input_goes_to_the_entities_of_the_role_a_player_holds() {
    let mut runtime = native(&by_role());
    assert!(!runtime.seat(0, Some("nobody")));
    assert!(!runtime.seat(kepler_runtime::MAX_PLAYERS, Some("pilot")));
    // Without a seat, player 0 controls nothing, whatever the `playerIndex` of `free` says.
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [3.0, 0.0, 0.0, 0.0]);
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
    assert!(runtime.seat(0, Some("pilot")));
    assert!(runtime.seat(1, Some("watcher")));
    runtime.tick().unwrap();
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.input(&press(1, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
    // A player who leaves the role controls nothing again.
    for _ in 0..10 {
        runtime.tick().unwrap();
    }
    assert!(runtime.seat(0, None));
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
}

/// Who holds a role is state of the world: a snapshot restores it.
#[test]
fn a_snapshot_keeps_the_seats() {
    let project = by_role();
    let mut runtime = native(&project);
    assert!(runtime.seat(0, Some("pilot")));
    let saved = runtime.world().save().unwrap();
    let mut again = native(&project);
    again.world_mut().load(&saved).unwrap();
    again.input(&press(0, &["Zap"])).unwrap();
    again.tick().unwrap();
    assert_eq!(counts(&again, "mine"), [2.0, 1.0, 0.0, 0.0]);
}

/// A project with no ability granted to an input keeps the world it had, even where a role
/// `controls` an entity: nothing for input to route to.
#[test]
fn roles_add_no_state_without_a_grant_bound_to_an_input() {
    let with = load("project");
    assert!(with.roles.iter().any(|role| !role.controls.is_empty()));
    let mut without = with.clone();
    without.roles.clear();
    let script = || Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let start = |project: &Project| {
        let scripts = BTreeMap::from([("drift".to_string(), (script(), 1))]);
        Runtime::new(project, scripts, SEED).unwrap()
    };
    assert_eq!(
        start(&with).world().hash().unwrap(),
        start(&without).world().hash().unwrap()
    );
}

/// A seat change ends the edges of the last role: an action held across it is a press for the new
/// role, and its release activates nothing that never saw the press.
#[test]
fn a_new_seat_starts_the_edges_again() {
    let mut project = by_role();
    project.roles[1].controls = vec!["free".into()];
    project.roles[1].seats = Some(1);
    let mut runtime = native(&project);
    // `Let`, held while seated as pilot, let go as watcher: released on neither entity.
    assert!(runtime.seat(0, Some("pilot")));
    runtime.input(&press(0, &["Let"])).unwrap();
    runtime.tick().unwrap();
    assert!(runtime.seat(0, Some("watcher")));
    runtime.tick().unwrap();
    assert_eq!(count(&runtime, "mine", "Lets"), 0.0);
    assert_eq!(count(&runtime, "free", "Lets"), 0.0);
    // `Zap`, held with no seat, is a press for the role that the player takes while holding it.
    assert!(runtime.seat(0, None));
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert!(runtime.seat(0, Some("pilot")));
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
    // Taking the role one holds again changes nothing: the hold goes on.
    assert!(runtime.seat(0, Some("pilot")));
    runtime.input(&press(0, &["Let"])).unwrap();
    runtime.tick().unwrap();
    runtime.input(&press(0, &["Let"])).unwrap();
    assert!(runtime.seat(0, Some("pilot")));
    runtime.tick().unwrap();
    runtime.tick().unwrap();
    assert_eq!(count(&runtime, "mine", "Lets"), 1.0);
}

/// The entities each role controls are part of the content: a replay made with other controls
/// says so in its header.
#[test]
fn the_header_changes_with_what_a_role_controls() {
    let project = by_role();
    let mut other = project.clone();
    other.roles[0].controls = vec!["free".into()];
    assert_ne!(
        native(&project).header().content,
        native(&other).header().content
    );
    // Only where input goes by role: other projects keep their headers.
    let plain = self::project();
    let mut named = plain.clone();
    named.roles = vec![project.roles[1].clone()];
    assert_eq!(
        native(&plain).header().content,
        native(&named).header().content
    );
}
