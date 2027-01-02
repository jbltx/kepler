//! Runs the neutral project in `tests/project`: one block, `drift`, whose system moves the resource
//! `drift.offset` by one each tick and by what players push and pull. And a ball that falls onto a
//! static floor, and a box pushed sideways through a region that raises its `Speed` while it is in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_ecs::Part;
use kepler_physics::Physics;
use kepler_project::{Project, Step};
use kepler_replay::{Game, Recorder, play};
use kepler_rollback::Pads;
use kepler_runtime::{Actions, Error, Outcome, Runtime, Seats, Session, Taker};
use kepler_script::{Engine, Script, Table};
use kepler_server::{Player, Rules};
use kepler_ugas::AttributeId;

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
    assert_eq!(placements, 3);
    assert_eq!(runtime.world().entity_count(), 3);
    assert_eq!(runtime.name(), "drift-field");
}

/// A placement without an instance has an entity too, in the order of the placements.
#[test]
fn each_placement_has_its_entity_named_or_not() {
    let mut project = loaded();
    let mut unnamed = project.game.scenes[0].placements[0].clone();
    unnamed.instance = None;
    unnamed.position = Some([7.0, 8.0, 9.0]);
    project.game.scenes[0].placements.insert(1, unnamed);
    let runtime = start(&project);
    let all = runtime.placements();
    let named = ["thing-1", "thing-2", "floor"].map(|i| runtime.entity(i).unwrap());
    assert_eq!(all.len(), 4);
    assert_eq!([all[0], all[2], all[3]], named);
    assert!(!named.contains(&all[1]));
    let anchors = runtime.world().read::<kepler_ugas::Anchor>();
    assert_eq!(anchors.get(all[1]).unwrap().position, [7.0, 8.0, 9.0]);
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

/// The bodies live in `project.toml`, not in a document. A replay must still refuse a project whose
/// bodies differ.
#[test]
fn the_header_holds_the_bodies() {
    let (project, runtime) = native();
    let header = |project: &Project| start(project).header().content;
    let changed = |index: usize, change: fn(&mut kepler_project::Body)| {
        let mut other = project.clone();
        change(&mut other.bodies[index]);
        header(&other)
    };
    // The box, pushed sideways, and the floor.
    for other in [
        changed(1, |body| body.velocity[0] += 1.0),
        changed(1, |body| {
            body.shape = kepler_project::Shape::Sphere { radius: 0.75 };
        }),
        changed(2, |body| body.motion = kepler_project::Motion::Dynamic),
    ] {
        assert_ne!(runtime.header().content, other);
    }
    let mut swapped = project.clone();
    swapped.bodies.swap(0, 1);
    assert_ne!(runtime.header().content, header(&swapped));
    // -0 equals 0, so a replay of the same project must not be refused over its sign.
    assert_eq!(project.bodies[2].velocity, [0.0; 3]);
    assert_eq!(
        runtime.header().content,
        changed(2, |body| body.velocity = [-0.0; 3])
    );
}

#[test]
fn pads_give_each_player_actions_and_junk_counts_as_nothing() {
    let (_, mut runtime) = native();
    assert!(runtime.seat(0, Some("pilot")));
    assert!(runtime.seat(1, Some("helper")));
    let pad = |name: &str, value: f64| BTreeMap::from([(name.to_string(), value)]);
    runtime.pads(&[pad("Push", 2.0), pad("Pull", 0.5)]);
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 2.5);
    runtime.pads(&[pad("Jump", 9.0), pad("Push", f64::INFINITY)]);
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 3.5);
}

/// Without roles there is no rule to apply: every player's pad counts, and nobody holds a role.
#[test]
fn pads_of_a_project_without_roles_all_count() {
    let mut project = loaded();
    project.roles.clear();
    let mut runtime = start(&project);
    assert!(runtime.seat(0, None));
    assert!(!runtime.seat(0, Some("pilot")));
    let pad = |name: &str, value: f64| BTreeMap::from([(name.to_string(), value)]);
    runtime.pads(&[pad("Pull", 0.5), pad("Push", 2.0)]);
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 2.5);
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

/// As the runtime takes their pads, see `pads_of_a_project_without_roles_all_count`.
#[test]
fn everybody_plays_in_a_project_without_roles() {
    let mut project = loaded();
    let mut seats = Seats::new(&project);
    seats.join(Taker::Person);
    assert_eq!((seats.plays(0), seats.plays(1)), (Some("pilot"), None));
    project.roles.clear();
    let mut seats = Seats::new(&project);
    assert_eq!(seats.plays(0), None, "nobody joined");
    assert!(!seats.allows(0, &push(0, "Push", 1.0)));
    for player in 0..17 {
        assert_eq!(seats.join(Taker::Person), (player, None));
    }
    assert_eq!((seats.plays(0), seats.plays(15)), (Some(""), Some("")));
    assert!(seats.allows(15, &push(15, "Pull", 1.0)));
    assert!(
        !seats.allows(15, &push(0, "Pull", 1.0)),
        "only for themselves"
    );
    // The runtime takes no input of a 17th.
    assert_eq!(seats.plays(16), None);
    assert!(!seats.allows(16, &push(16, "Pull", 1.0)));
    seats.leave(3);
    assert_eq!(seats.plays(3), None);
    assert!(!seats.allows(3, &push(3, "Pull", 1.0)));
}

#[test]
fn a_player_who_leaves_gives_back_the_seat_and_the_number() {
    let (project, _) = native();
    let mut seats = Seats::new(&project);
    assert_eq!(seats.join(Taker::Person), (0, Some("pilot")));
    assert_eq!(seats.join(Taker::Person), (1, Some("helper")));
    assert_eq!(
        seats.join_as(Taker::Agent, "pilot"),
        None,
        "its seat is taken"
    );
    seats.leave(0);
    assert_eq!(seats.role(0), None);
    assert!(!seats.allows(0, &push(0, "Push", 1.0)));
    // Twice, or one who never joined: nothing more to give back.
    seats.leave(0);
    seats.leave(9);
    assert_eq!(seats.join_as(Taker::Agent, "pilot"), Some(0));
    assert_eq!(seats.join_as(Taker::Agent, "pilot"), None);
    assert!(seats.allows(0, &push(0, "Push", 1.0)));
    assert_eq!(seats.role(1), Some("helper"), "the others stay");
    assert_eq!(seats.join(Taker::Person), (2, Some("helper")));
}

#[test]
fn a_player_joins_as_a_role_that_takes_them() {
    let (mut project, _) = native();
    project.roles[0].agents = false;
    let mut seats = Seats::new(&project);
    assert_eq!(seats.join_as(Taker::Agent, "pilot"), None);
    assert_eq!(seats.join_as(Taker::Agent, "nobody"), None);
    assert_eq!(seats.join_as(Taker::Agent, "watcher"), Some(0));
    assert_eq!(seats.join_as(Taker::Person, "pilot"), Some(1));
    for player in 2..kepler_runtime::MAX_PLAYERS {
        assert_eq!(seats.join_as(Taker::Agent, "helper"), Some(player));
    }
    assert_eq!(seats.join_as(Taker::Agent, "helper"), None);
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
    assert_eq!(
        cooked.names,
        [
            "Drift", "Drop", "Owner", "Pace", "Score", "Shun", "Strike", "Twice", "Warm"
        ]
    );
    let code = cook.store().get(cooked.hash).unwrap().unwrap();
    let hash = u64::from_le_bytes(cooked.hash.0[..8].try_into().unwrap());
    let wasm = |project: &Project| {
        let script = Script::wasm(&Engine::new(), &code).unwrap();
        let scripts = BTreeMap::from([("drift".to_string(), (script, hash))]);
        Runtime::new(project, scripts, SEED).unwrap()
    };
    let mut drift = wasm(&loaded());

    let hashes = run(&mut drift);
    assert!(drift.take_failures().is_empty());
    assert_eq!(offset(&drift), 40.0 + 0.5 * 6.0 - 0.25 * 4.0);
    assert_eq!(hashes, run(&mut start(&loaded())));

    // A round ends as in native code.
    let mut scored = wasm(&scoring());
    let hashes = run(&mut scored);
    assert!(scored.take_failures().is_empty());
    assert_eq!(scored.session(), reached(2));
    assert_eq!(hashes, run(&mut start(&scoring())));

    // The example of #976: `Shun` takes a body out of a region and keeps it out.
    let mut shunned = wasm(&shunning());
    let hashes = run(&mut shunned);
    assert!(shunned.take_failures().is_empty());
    assert_eq!(speed(&shunned, "thing-2"), 1.0);
    assert_eq!(hashes, run(&mut start(&shunning())));

    // The example of #943, with real UGAS: `Warm` applies an effect by a threshold.
    // The example of #975: `Twice` applies it twice and removes the first by its handle.
    for system in ["Warm", "Twice"] {
        let mut warmed = wasm(&warming(system));
        let hashes = run(&mut warmed);
        assert!(warmed.take_failures().is_empty());
        assert_eq!(speed(&warmed, "thing-1"), 2.0, "{system}");
        let entity = warmed.entity("thing-1").unwrap();
        let view = kepler_ugas::view(warmed.world(), entity).unwrap();
        assert_eq!(view.effects().count(), 1, "{system}");
        assert_eq!(hashes, run(&mut start(&warming(system))), "{system}");
    }

    // The example of #1001: `Strike` tries an ability with a range and a cooldown.
    let mut struck = wasm(&striking());
    let hashes = strike(&mut struck);
    assert!(struck.take_failures().is_empty());
    assert_eq!(struck_speeds(&struck), [2.0, 2.0, 1.0]);
    assert_eq!(hashes, strike(&mut start(&striking())));

    // The example of #1024: `Pace` reads components that the project gives its placements.
    let mut paced = wasm(&pacing());
    let mut native = start(&pacing());
    assert_eq!(
        paced.world().hash().unwrap(),
        native.world().hash().unwrap()
    );
    let hashes = strike(&mut paced);
    assert!(paced.take_failures().is_empty());
    assert_eq!(counted(&paced, "fast"), Some(vec![10.0 + 2.0 * 40.0]));
    assert_eq!(hashes, strike(&mut native));

    // The example of #1040: `Owner` reads who controls each entity, as the seats change.
    let mut owned = wasm(&owning());
    let hashes = own(&mut owned);
    assert!(owned.take_failures().is_empty());
    assert_eq!(hashes, own(&mut start(&owning())));

    // `Drop` despawns an entity that a player controls, and `Owner` asks in the same tick.
    let mut dropped = wasm(&dropping());
    let hashes = drop_and_own(&mut dropped);
    assert_eq!(dropped.take_failures(), Vec::<String>::new());
    assert_eq!(hashes, drop_and_own(&mut start(&dropping())));
}

/// The project of `tests/strike`, with `Strike` of the drift block as its only system.
fn striking() -> Project {
    with_one_system("tests/strike", "Strike")
}

/// The project of `tests/starts`, with `Pace` of the drift block as its only system.
fn pacing() -> Project {
    with_one_system("tests/starts", "Pace")
}

/// The project of `tests/starts`, with `Owner` of the drift block as its only system, and a role
/// of 2 seats that controls `slow` and `fast`, after a role of 1 seat that controls nothing.
fn owning() -> Project {
    let mut project = owned_paces();
    let role = |name: &str, seats, controls: &[&str]| kepler_project::Role {
        name: name.into(),
        seats: Some(seats),
        people: true,
        agents: true,
        sets: vec![],
        actions: vec![],
        controls: controls.iter().map(|c| (*c).to_owned()).collect(),
        camera: None,
    };
    project.roles = vec![role("lead", 1, &[]), role("pilot", 2, &["slow", "fast"])];
    project
}

fn owner(runtime: &Runtime, instance: &str) -> Option<Vec<f64>> {
    component(runtime, "drift_owner", instance)
}

/// Seats players 1 and 2 as pilots, lets player 1 go, seats them again, and despawns the entity of
/// player 1, with a tick after each and the hash after each tick.
fn own(runtime: &mut Runtime) -> Vec<u64> {
    let mut hashes = vec![];
    for (player, role) in [
        (1, Some("pilot")),
        (2, Some("pilot")),
        (1, None),
        (1, Some("pilot")),
    ] {
        assert!(runtime.seat(player, role));
        runtime.tick().unwrap();
        hashes.push(runtime.world().hash().unwrap());
    }
    let slow = runtime.entity("slow").unwrap();
    assert!(runtime.world_mut().despawn(slow));
    runtime.tick().unwrap();
    hashes.push(runtime.world().hash().unwrap());
    hashes
}

/// [`owning`] with `Drop` before `Owner` in the tick, and `slow` marked to drop.
fn dropping() -> Project {
    let mut project = owning();
    project.blocks[0].systems.push("Drop".into());
    project.tick.insert(
        0,
        kepler_project::SystemRef {
            block: "drift".into(),
            system: "Drop".into(),
        },
    );
    project.order.push(Step::System(1));
    project.starts = vec![kepler_project::Start {
        scene: "Row".into(),
        placement: "slow".into(),
        components: BTreeMap::from([("drift_drop".into(), vec![1.0])]),
    }];
    project
}

/// Seats players 1 and 2 as pilots before the first tick, which drops the entity of player 1, and
/// the hash after each of 3 ticks.
fn drop_and_own(runtime: &mut Runtime) -> Vec<u64> {
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    (0..3)
        .map(|_| {
            runtime.tick().unwrap();
            runtime.world().hash().unwrap()
        })
        .collect()
}

/// A system that asks after another one despawned an entity in the same tick doesn't get it.
#[test]
fn an_entity_despawned_in_the_tick_is_nobodys_for_the_next_system() {
    let mut runtime = start(&dropping());
    let (slow, fast) = (
        runtime.entity("slow").unwrap(),
        runtime.entity("fast").unwrap(),
    );
    drop_and_own(&mut runtime);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert!(!runtime.world().contains(slow));
    assert_eq!(owner(&runtime, "fast"), Some(vec![2.0]));
    assert_eq!(runtime.player_of(fast), Some(2));
}

/// An entity that a system despawned is nobody's, and the other seat keeps its entity, also after a
/// restore. A restore from before takes it back.
#[test]
fn a_despawned_entity_is_nobodys_and_no_seat_moves() {
    let mut runtime = start(&owning());
    let (slow, fast) = (
        runtime.entity("slow").unwrap(),
        runtime.entity("fast").unwrap(),
    );
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    runtime.tick().unwrap();
    let before = runtime.world().save().unwrap();
    assert!(runtime.world_mut().despawn(slow));
    let check = |runtime: &mut Runtime| {
        runtime.tick().unwrap();
        assert_eq!(runtime.take_failures(), Vec::<String>::new());
        assert_eq!(runtime.seat_entity(1), None);
        assert_eq!(runtime.seat_entity(2), Some(fast));
        assert_eq!(runtime.player_of(slow), None);
        assert_eq!(owner(runtime, "fast"), Some(vec![2.0]));
    };
    check(&mut runtime);
    let after = runtime.world().save().unwrap();
    runtime.world_mut().load(&after).unwrap();
    check(&mut runtime);
    runtime.world_mut().load(&before).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.seat_entity(1), Some(slow));
    assert_eq!(owner(&runtime, "slow"), Some(vec![1.0]));
}

/// A system reads who controls an entity by the rule of the seats: a seat keeps its entity when
/// another one leaves, and a restore takes the seats back with the world.
#[test]
fn a_system_reads_the_player_who_controls_an_entity() {
    let mut runtime = start(&owning());
    let (slow, fast) = (
        runtime.entity("slow").unwrap(),
        runtime.entity("fast").unwrap(),
    );
    runtime.tick().unwrap();
    assert_eq!(owner(&runtime, "slow"), None, "nobody holds a seat");
    assert!(runtime.seat(0, Some("lead")));
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(owner(&runtime, "slow"), Some(vec![1.0]));
    assert_eq!(owner(&runtime, "fast"), Some(vec![2.0]));
    assert_eq!(owner(&runtime, "still"), None, "no role controls it");
    assert_eq!(runtime.player_of(slow), Some(1));
    assert_eq!(runtime.player_of(fast), Some(2));
    let saved = runtime.world().save().unwrap();
    // Player 1 leaves: player 2 keeps theirs, and nobody has the other.
    assert!(runtime.seat(1, None));
    runtime.tick().unwrap();
    assert_eq!(owner(&runtime, "slow"), None);
    assert_eq!(owner(&runtime, "fast"), Some(vec![2.0]));
    assert_eq!(runtime.player_of(slow), None);
    // A holder outside of the numbered seats takes the free one.
    assert!(runtime.seat(5, Some("pilot")));
    runtime.tick().unwrap();
    assert_eq!(owner(&runtime, "slow"), Some(vec![5.0]));
    // Player 1 comes back to their numbered seat, and player 5 has the first entity too: the first
    // player controls it.
    assert!(runtime.seat(1, Some("pilot")));
    runtime.tick().unwrap();
    assert_eq!(runtime.seat_entity(5), Some(slow));
    assert_eq!(owner(&runtime, "slow"), Some(vec![1.0]));
    assert_eq!(runtime.player_of(slow), Some(1));
    // A restore, as a rollback does, takes the seats back.
    runtime.world_mut().load(&saved).unwrap();
    runtime.tick().unwrap();
    assert_eq!(owner(&runtime, "slow"), Some(vec![1.0]));
    assert_eq!(owner(&runtime, "fast"), Some(vec![2.0]));
}

/// The project of `tests/starts` with `Owner` as its only system, and no starts: `Owner` declares
/// none of their components.
fn owned_paces() -> Project {
    let mut project = with_one_system("tests/starts", "Owner");
    project.starts.clear();
    project
}

/// Where no role `controls` anything, a player controls the first placement with their
/// `playerIndex`, with a seat or without.
#[test]
fn without_roles_that_control_a_player_has_their_player_index() {
    let mut project = owned_paces();
    for placement in &mut project.game.scenes[0].placements {
        placement.player = match placement.instance.as_deref() {
            Some("slow" | "still") => Some(3),
            _ => None,
        };
    }
    let mut runtime = start(&project);
    runtime.tick().unwrap();
    assert_eq!(owner(&runtime, "slow"), Some(vec![3.0]));
    assert_eq!(owner(&runtime, "fast"), None);
    assert_eq!(runtime.seat_entity(3), runtime.entity("slow"));
    let still = runtime.entity("still").unwrap();
    assert_eq!(runtime.player_of(still), None, "only the first");
}

fn with_one_system(folder: &str, system: &str) -> Project {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join(folder);
    let mut project =
        kepler_project::load(&folder).unwrap_or_else(|problems| panic!("{problems:#?}"));
    let mut drift = loaded().blocks;
    drift[0].systems = vec![system.into()];
    project.blocks = drift;
    project.tick = vec![kepler_project::SystemRef {
        block: "drift".into(),
        system: system.into(),
    }];
    project.order.push(Step::System(0));
    project
}

fn component(runtime: &Runtime, name: &str, instance: &str) -> Option<Vec<f64>> {
    let entity = runtime.entity(instance).unwrap();
    let table = runtime.world().part::<Table>(name);
    table.get(entity).map(<[f64]>::to_vec)
}

fn counted(runtime: &Runtime, instance: &str) -> Option<Vec<f64>> {
    component(runtime, "drift_count", instance)
}

/// Makes one number of one component all that the first entry holds.
fn give(starts: &mut [kepler_project::Start], name: &str, number: f64) {
    starts[0].components = BTreeMap::from([(name.into(), vec![number])]);
}

#[test]
fn a_placement_starts_with_the_components_of_the_project() {
    let mut runtime = start(&pacing());
    // Before the first tick.
    assert_eq!(component(&runtime, "drift_pace", "slow"), Some(vec![0.5]));
    assert_eq!(component(&runtime, "drift_pace", "fast"), Some(vec![2.0]));
    assert_eq!(component(&runtime, "drift_pace", "still"), None);
    assert_eq!(counted(&runtime, "fast"), Some(vec![10.0]));
    runtime.tick().unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(counted(&runtime, "slow"), Some(vec![1.0]));
    assert_eq!(counted(&runtime, "fast"), Some(vec![14.0]));
    assert_eq!(counted(&runtime, "still"), None);
}

#[test]
fn the_header_holds_what_placements_start_with() {
    let changed = |change: fn(&mut Vec<kepler_project::Start>)| {
        let mut project = pacing();
        change(&mut project.starts);
        let runtime = start(&project);
        (runtime.header().content, runtime.world().hash().unwrap())
    };
    let first = changed(|_| {});
    for other in [
        changed(|starts| give(starts, "drift_pace", 0.25)),
        changed(|starts| starts[0].placement = "still".into()),
        changed(|starts| give(starts, "drift_count", 0.5)),
        changed(Vec::clear),
    ] {
        assert_ne!(first.0, other.0);
        assert_ne!(first.1, other.1);
    }
    // The order of the file changes nothing in the world, and neither does the sign of a zero.
    assert_eq!(first, changed(|starts| starts.swap(0, 1)));
    assert_eq!(
        changed(|starts| give(starts, "drift_pace", 0.0)),
        changed(|starts| give(starts, "drift_pace", -0.0))
    );
    // Nothing to start with is the same as no entry.
    let mut empty = pacing();
    empty.starts.iter_mut().for_each(|s| s.components.clear());
    assert_eq!(changed(Vec::clear).0, start(&empty).header().content);
}

#[test]
fn a_start_that_the_world_cant_take_is_refused_with_its_placement() {
    let refused = |mut project: Project, change: fn(&mut Vec<kepler_project::Start>)| {
        change(&mut project.starts);
        let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
        let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
        let Err(Error::Start(why)) = Runtime::new(&project, scripts, SEED) else {
            panic!("the project runs");
        };
        why
    };
    let slow = "project.toml: starts: scene Row, placement slow: ";
    for name in ["drift_speed", "ugas.clock", "world"] {
        let mut project = pacing();
        give(&mut project.starts, name, 1.0);
        assert_eq!(
            refused(project, |_| {}),
            format!("{slow}no system of a block declares a component {name}")
        );
    }
    for number in [f64::NAN, f64::INFINITY] {
        let mut project = pacing();
        give(&mut project.starts, "drift_pace", number);
        assert_eq!(
            refused(project, |_| {}),
            format!("{slow}drift_pace holds a number that isn't finite")
        );
    }
    let mut project = with_one_system("tests/starts", "Drift");
    give(&mut project.starts, "drift.offset", 1.0);
    assert_eq!(
        refused(project, |_| {}),
        format!("{slow}drift.offset is a resource of a block, not a component")
    );
    assert_eq!(
        refused(pacing(), |starts| starts[1].placement = "slow".into()),
        format!("{slow}has its components already")
    );
    for (scene, placement) in [("Row", "gone"), ("Column", "slow")] {
        let mut project = pacing();
        project.starts[0].scene = scene.into();
        project.starts[0].placement = placement.into();
        assert_eq!(
            refused(project, |_| {}),
            format!(
                "project.toml: starts: scene {scene}, placement {placement}: there is no such placement"
            )
        );
    }
}

/// Ticks, and the hash after each tick.
fn strike(runtime: &mut Runtime) -> Vec<u64> {
    (0..40)
        .map(|_| {
            runtime.tick().unwrap();
            runtime.world().hash().unwrap()
        })
        .collect()
}

fn struck_speeds(runtime: &Runtime) -> [f64; 3] {
    ["near", "dummy", "far"].map(|instance| speed(runtime, instance))
}

/// `near` strikes `dummy` at the first tick, and the system warms `near` for it. Its cooldown holds
/// back each later try. `far` is out of range of both, and `dummy` has no `Strike`.
#[test]
fn a_system_tries_an_ability_and_sees_it_start_once() {
    let mut runtime = start(&striking());
    runtime.tick().unwrap();
    assert!(runtime.take_failures().is_empty());
    assert_eq!(struck_speeds(&runtime), [2.0, 2.0, 1.0]);
    strike(&mut runtime);
    assert!(runtime.take_failures().is_empty());
    assert_eq!(struck_speeds(&runtime), [2.0, 2.0, 1.0]);
}

/// The project with `system` of the drift block after `Drift`.
fn warming(system: &str) -> Project {
    with_drift(system)
}

/// The project with `Shun` after `Drift`.
fn shunning() -> Project {
    with_drift("Shun")
}

/// The project with a system of the drift block after `Drift`.
fn with_drift(system: &str) -> Project {
    let mut project = loaded();
    project.blocks[0].systems.push(system.into());
    project.tick.push(kepler_project::SystemRef {
        block: "drift".into(),
        system: system.into(),
    });
    project.order.push(Step::System(1));
    project
}

/// The project with `Score` after `Drift`: a round ends when the offset reaches 20.
fn scoring() -> Project {
    let mut project = loaded();
    project.blocks[0].systems.push("Score".into());
    project.tick.push(kepler_project::SystemRef {
        block: "drift".into(),
        system: "Score".into(),
    });
    project.order.push(Step::System(1));
    project
}

fn reached(resets: u64) -> Session {
    Session {
        resets,
        outcome: Some(Outcome {
            label: "reached".into(),
            players: vec![0],
        }),
    }
}

#[test]
fn a_system_sets_an_outcome_and_restarts() {
    let mut runtime = start(&scoring());
    assert_eq!(runtime.session(), Session::default());
    assert!(runtime.session().flags(Some(0)).is_empty());
    for _ in 0..19 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.session(), Session::default());
    runtime.tick().unwrap();
    assert_eq!(offset(&runtime), 0.0, "the round started again");
    let session = runtime.session();
    assert_eq!(session, reached(1));
    // What a HUD names.
    assert_eq!(Session::NUMBERS, ["session.resets"]);
    assert_eq!(session.numbers(), [("session.resets", 1.0)]);
    assert_eq!(runtime.values("session.resets"), Some(vec![1.0]));
    assert_eq!(
        session.flags(Some(0)),
        [
            "session.outcome",
            "session.outcome.reached",
            "session.outcome.mine"
        ]
    );
    assert_eq!(
        session.flags(Some(1)),
        ["session.outcome", "session.outcome.reached"]
    );
    assert_eq!(session.flags(None).len(), 2);
    for _ in 0..20 {
        runtime.tick().unwrap();
    }
    assert_eq!(runtime.session(), reached(2));
    assert!(runtime.take_failures().is_empty());
}

#[test]
fn the_replay_holds_the_session() {
    let project = scoring();
    let runtime = start(&project);
    let header = runtime.header();
    let mut recorder = Recorder::new(runtime, header, 10);
    for tick in 0..50 {
        if tick == 30 {
            recorder.input(push(0, "Push", 1.5)).unwrap();
        }
        recorder.advance(1).unwrap();
    }
    let (replay, played) = recorder.finish().unwrap();
    assert_eq!(played.session(), reached(2));
    let again = play(&replay, start(&project), || start(&project)).unwrap();
    assert_eq!(again.session(), played.session());
    assert_eq!(
        again.world().hash().unwrap(),
        played.world().hash().unwrap()
    );
    // A snapshot from before the first reset, loaded into a runtime that went on.
    let mut early = start(&project);
    let snapshot = early.world().save().unwrap();
    for _ in 0..25 {
        early.tick().unwrap();
    }
    assert_eq!(early.session().resets, 1);
    early.world_mut().load(&snapshot).unwrap();
    assert_eq!(early.session(), Session::default());
}

/// Systems for the tests below, as native code. Each test gives the drift block other systems.
mod systems {
    use kepler_sdk::{Access, Pose, System, Tick, component, resource};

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

    /// An outcome for a player who can't play, and a count that isn't one.
    pub struct Cheat;
    impl System for Cheat {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] =
            &[kepler_sdk::session::OUTCOME, kepler_sdk::session::RESETS];
        fn run(tick: &mut Tick) {
            if tick.resets() == 0 {
                tick.set_outcome("fair", &[]);
                tick.reset();
            } else {
                tick.set_outcome("unfair", &[99]);
                tick.set_resource("session.resets", &[0.5]);
            }
        }
    }

    /// An outcome's label must have a byte or more.
    pub struct Blank;
    impl System for Blank {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[kepler_sdk::session::OUTCOME];
        fn run(tick: &mut Tick) {
            tick.set_outcome("", &[]);
        }
    }

    /// An outcome whose label would give every viewer the flag `mine`.
    pub struct Mine;
    impl System for Mine {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[kepler_sdk::session::OUTCOME];
        fn run(tick: &mut Tick) {
            let label = "mine".bytes().map(f64::from);
            let value: Vec<f64> = [1.0, 0.0].into_iter().chain(label).collect();
            tick.set_resource("session.outcome", &value);
        }
    }

    /// A count of resets that the next reset can't add one to.
    pub struct Huge;
    impl System for Huge {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[kepler_sdk::session::RESETS];
        fn run(tick: &mut Tick) {
            tick.set_resource("session.resets", &[9_007_199_254_740_992.0]);
        }
    }

    /// The last count of resets, then one reset more.
    pub struct Last;
    impl System for Last {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[kepler_sdk::session::RESETS];
        fn run(tick: &mut Tick) {
            if tick.resets() == 0 {
                let last = kepler_sdk::session::MAX_RESETS as f64;
                tick.set_resource("session.resets", &[last]);
            } else {
                tick.reset();
            }
        }
    }

    pub struct Score;
    impl System for Score {
        const READS: &'static [Access] = &[component("session.outcome")];
        const WRITES: &'static [Access] = &[];
        fn run(_: &mut Tick) {}
    }

    pub struct Clock;
    impl System for Clock {
        const READS: &'static [Access] = &[component("ugas.clock")];
        const WRITES: &'static [Access] = &[];
        fn run(_: &mut Tick) {}
    }

    /// Asks about the bodies of the scene, and writes the answers.
    pub struct Look;
    impl System for Look {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.look")];
        fn run(tick: &mut Tick) {
            let all = tick.overlap_sphere([0.0; 3], 30.0);
            let [ball, pushed, floor] = all[..] else {
                panic!("{all:?}");
            };
            let near = tick.overlap_sphere([0.0; 3], 1.0) == [ball];
            let boxed =
                tick.overlap_box([2.0, 0.0, 0.0], [0.3; 3], [0.0, 0.0, 0.0, 1.0]) == [pushed];
            let cone = tick.overlap_cone([-5.0, 0.0, 0.0], [1.0, 0.0, 0.0], 10.0, 0.1);
            let hits = tick.cast_ray([-5.0, 0.0, 0.0], [20.0, 0.0, 0.0]);
            let first = hits[0];
            let sees = tick.sees(ball, pushed) && tick.sees(ball, floor) && tick.sees(ball, ball);
            let pose = tick.pose(pushed);
            let speed = tick.velocity(pushed)[0];
            tick.set_resource(
                "t.look",
                &[
                    f64::from(u8::from(near)),
                    f64::from(u8::from(boxed)),
                    f64::from(u8::from(cone == [ball, pushed])),
                    f64::from(u8::from(first.entity == ball)),
                    first.distance,
                    first.normal[0],
                    f64::from(u8::from(sees)),
                    pose.position[0],
                    pose.rotation[3],
                    speed,
                    f64::from(u32::try_from(hits.len()).unwrap()),
                ],
            );
        }
    }

    /// Asks where an entity without a body is.
    pub struct Lost;
    impl System for Lost {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.look")];
        fn run(tick: &mut Tick) {
            tick.set_resource("t.look", &[1.0]);
            let new = tick.spawn();
            let _ = tick.pose(new);
        }
    }

    /// Asks a question without an answer.
    pub struct Odd;
    impl System for Odd {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[];
        fn run(tick: &mut Tick) {
            let _ = tick.overlap_cone([0.0; 3], [0.0; 3], 1.0, 0.5);
        }
    }

    /// Warms each body near the origin whose `Speed` is under 1.5, then grants and revokes a
    /// tag, and writes what it saw: the speeds, then the tag counts.
    pub struct Tend;
    impl System for Tend {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.tend")];
        fn run(tick: &mut Tick) {
            let mut seen = vec![];
            let bodies = tick.overlap_sphere([0.0; 3], 30.0);
            for body in &bodies {
                if tick.attribute(*body, "Speed") < 1.5 {
                    assert!(tick.apply_effect(*body, "Warmth").is_some());
                }
                seen.push(tick.attribute(*body, "Speed"));
                seen.push(tick.base_attribute(*body, "Speed"));
            }
            let first = bodies[0];
            let count =
                |tick: &Tick| f64::from(u32::try_from(tick.tag_count(first, "State")).unwrap());
            assert!(tick.grant_tag(first, "State.Cold"));
            assert!(tick.grant_tag(first, "State.Cold"));
            seen.push(count(tick));
            assert!(tick.has_tag(first, "State.Cold"));
            assert!(tick.revoke_tag(first, "State.Cold"));
            seen.push(count(tick));
            assert!(tick.revoke_tag(first, "State.Cold"));
            assert!(!tick.revoke_tag(first, "State.Cold"));
            seen.push(count(tick));
            tick.set_resource("t.tend", &seen);
        }
    }

    /// Removes the warmth of each body, and writes how many went.
    pub struct Cool;
    impl System for Cool {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.tend")];
        fn run(tick: &mut Tick) {
            let bodies = tick.overlap_sphere([0.0; 3], 30.0);
            let gone: u64 = bodies
                .iter()
                .map(|b| tick.remove_effect(*b, "Warmth"))
                .sum();
            tick.set_resource("t.tend", &[f64::from(u32::try_from(gone).unwrap())]);
        }
    }

    /// Applies `Line`, which waits in a queue, twice to the first body, then removes it, and writes
    /// how many went.
    pub struct Queue;
    impl System for Queue {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.tend")];
        fn run(tick: &mut Tick) {
            let first = tick.overlap_sphere([0.0; 3], 30.0)[0];
            assert!(tick.apply_effect(first, "Line").is_some());
            assert!(tick.apply_effect(first, "Line").is_some());
            let gone = tick.remove_effect(first, "Line");
            tick.set_resource("t.tend", &[f64::from(u32::try_from(gone).unwrap())]);
        }
    }

    /// Applies `Warmth` twice to the first body, and `Line`, which waits in a queue, twice to the
    /// second. Removes the first warmth and the second line by handle, and writes the handles,
    /// then the speed of the first body.
    pub struct ByHandle;
    impl System for ByHandle {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.tend")];
        fn run(tick: &mut Tick) {
            let bodies = tick.overlap_sphere([0.0; 3], 30.0);
            let [first, second] = [bodies[0], bodies[1]];
            let handles = [
                tick.apply_effect(first, "Warmth"),
                tick.apply_effect(first, "Warmth"),
                tick.apply_effect(second, "Line"),
                tick.apply_effect(second, "Line"),
            ]
            .map(Option::unwrap);
            tick.remove_effect_by_handle(first, handles[0]);
            tick.remove_effect_by_handle(second, handles[3]);
            let mut seen: Vec<f64> = handles.iter().map(|h| *h as f64).collect();
            seen.push(tick.attribute(first, "Speed"));
            tick.set_resource("t.tend", &seen);
        }
    }

    /// Removes an effect by its handle twice, after a first write.
    pub struct Stale;
    impl System for Stale {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.tend")];
        fn run(tick: &mut Tick) {
            tick.set_resource("t.tend", &[1.0]);
            let body = tick.overlap_sphere([0.0; 3], 30.0)[0];
            let handle = tick.apply_effect(body, "Warmth").unwrap();
            tick.remove_effect_by_handle(body, handle);
            tick.remove_effect_by_handle(body, handle);
        }
    }

    /// Each of these names something that the game lacks, after a first write.
    macro_rules! unknown {
        ($name:ident, |$tick:ident, $body:ident| $what:expr) => {
            pub struct $name;
            impl System for $name {
                const READS: &'static [Access] = &[];
                const WRITES: &'static [Access] = &[resource("t.tend")];
                fn run($tick: &mut Tick) {
                    $tick.set_resource("t.tend", &[1.0]);
                    let $body = $tick.overlap_sphere([0.0; 3], 30.0)[0];
                    let _ = $what;
                }
            }
        };
    }
    unknown!(NoEffect, |tick, body| tick.apply_effect(body, "Frost"));
    unknown!(NoRemoval, |tick, body| tick.remove_effect(body, "Frost"));
    unknown!(NoAttribute, |tick, body| tick.attribute(body, "Mood"));
    unknown!(NoTag, |tick, body| tick.grant_tag(body, "State.Hot"));
    unknown!(NoTagToRead, |tick, body| tick.has_tag(body, "State.Hot"));
    unknown!(NoController, |tick, _body| {
        let new = tick.spawn();
        tick.attribute(new, "Speed")
    });

    /// Moves the ball up and turns it, sends the box the other way and spins it, and writes what it
    /// reads back.
    pub struct Move;
    impl System for Move {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.look")];
        fn run(tick: &mut Tick) {
            let all = tick.overlap_sphere([0.0; 3], 30.0);
            let [ball, pushed, _floor] = all[..] else {
                panic!("{all:?}");
            };
            let up = Pose {
                position: [0.0, 10.0, 0.0],
                rotation: [0.0, 0.6, 0.0, 0.8],
            };
            tick.set_pose(ball, up);
            tick.set_velocity(pushed, [0.0, 0.0, -2.0]);
            tick.set_angular_velocity(pushed, [0.0, 3.0, 0.0]);
            let pose = tick.pose(ball);
            let mut look = pose.position.to_vec();
            look.extend(pose.rotation);
            look.extend(tick.velocity(pushed));
            tick.set_resource("t.look", &look);
        }
    }

    /// Moves the ball, then tries to move the floor, which is static.
    pub struct Still;
    impl System for Still {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[];
        fn run(tick: &mut Tick) {
            let all = tick.overlap_sphere([0.0; 3], 30.0);
            let up = Pose {
                position: [0.0, 10.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
            };
            tick.set_pose(all[0], up);
            tick.set_velocity(all[2], [0.0, 1.0, 0.0]);
        }
    }

    /// Takes each warmed body out of the regions, and doesn't keep it out. Adds how many regions it
    /// left to `t.left`.
    pub struct Leave;
    impl System for Leave {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.left")];
        fn run(tick: &mut Tick) {
            let mut left = tick.resource("t.left").first().copied().unwrap_or(0.0);
            for body in tick.overlap_sphere([0.0; 3], 30.0) {
                if tick.attribute(body, "Speed") > 1.0 {
                    left += tick.leave_regions(body) as f64;
                }
            }
            tick.set_resource("t.left", &[left]);
        }
    }

    /// Keeps every body out of the regions for the first 40 ticks, then lets them in. `t.gate`
    /// holds the ticks, then what each call answered, once: at the first tick and at the 40th.
    pub struct Gate;
    impl System for Gate {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.gate")];
        fn run(tick: &mut Tick) {
            let mut gate = tick.resource("t.gate");
            if gate.is_empty() {
                gate.push(0.0);
            }
            let out = gate[0] < 40.0;
            for body in tick.overlap_sphere([0.0; 3], 30.0) {
                let changed = tick.keep_out_of_regions(body, out);
                if gate[0] == 0.0 || gate[0] == 40.0 {
                    gate.push(f64::from(u8::from(changed)));
                }
            }
            gate[0] += 1.0;
            tick.set_resource("t.gate", &gate);
        }
    }

    /// Queues one more `Warmth` on each warmed body behind the region's, then takes the body out of
    /// the regions. `t.left` holds how many regions it left.
    pub struct Pile;
    impl System for Pile {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.left")];
        fn run(tick: &mut Tick) {
            for body in tick.overlap_sphere([0.0; 3], 30.0) {
                if tick.attribute(body, "Speed") > 1.0 {
                    tick.apply_effect(body, "Warmth");
                    let left = tick.leave_regions(body) as f64;
                    tick.set_resource("t.left", &[left]);
                }
            }
        }
    }

    /// Takes an entity that isn't alive out of the regions.
    pub struct NoOne;
    impl System for NoOne {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.left")];
        fn run(tick: &mut Tick) {
            tick.set_resource("t.left", &[1.0]);
            let gone = tick.spawn();
            tick.despawn(gone);
            tick.leave_regions(gone);
        }
    }

    /// At the first tick, spawns an entity, keeps it out of the regions, and despawns it.
    pub struct Vanish;
    impl System for Vanish {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.n")];
        fn run(tick: &mut Tick) {
            vanish(tick, true);
        }
    }

    /// `Vanish` without keeping it out.
    pub struct Blink;
    impl System for Blink {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[resource("t.n")];
        fn run(tick: &mut Tick) {
            vanish(tick, false);
        }
    }

    fn vanish(tick: &mut Tick, out: bool) {
        if tick.resource("t.n").is_empty() {
            let new = tick.spawn();
            if out {
                tick.keep_out_of_regions(new, true);
            }
            tick.despawn(new);
        }
        tick.set_resource("t.n", &[1.0]);
    }

    /// Moves an entity without a body.
    pub struct Ghost;
    impl System for Ghost {
        const READS: &'static [Access] = &[];
        const WRITES: &'static [Access] = &[];
        fn run(tick: &mut Tick) {
            let new = tick.spawn();
            tick.set_velocity(new, [1.0, 0.0, 0.0]);
        }
    }

    kepler_sdk::script! {
        system "Tend" = Tend;
        system "Cool" = Cool;
        system "NoEffect" = NoEffect;
        system "NoRemoval" = NoRemoval;
        system "NoAttribute" = NoAttribute;
        system "NoTag" = NoTag;
        system "NoTagToRead" = NoTagToRead;
        system "Queue" = Queue;
        system "ByHandle" = ByHandle;
        system "Stale" = Stale;
        system "NoController" = NoController;
        system "Move" = Move;
        system "Still" = Still;
        system "Ghost" = Ghost;
        system "Leave" = Leave;
        system "Gate" = Gate;
        system "Pile" = Pile;
        system "NoOne" = NoOne;
        system "Vanish" = Vanish;
        system "Blink" = Blink;
        system "Look" = Look;
        system "Lost" = Lost;
        system "Odd" = Odd;
        system "Double" = Double;
        system "Add" = Add;
        system "First" = First;
        system "Each" = Each;
        system "World" = World;
        system "Actions" = Actions;
        system "Clock" = Clock;
        system "Cheat" = Cheat;
        system "Blank" = Blank;
        system "Score" = Score;
        system "Mine" = Mine;
        system "Huge" = Huge;
        system "Last" = Last;
    }
}

/// The project with the test systems in place of `Drift`, ticked in this order.
fn with_systems(tick: &[&str]) -> Result<Runtime, Error> {
    with_systems_of(loaded(), tick)
}

fn with_systems_of(mut project: Project, tick: &[&str]) -> Result<Runtime, Error> {
    project.blocks[0].systems = tick.iter().map(|s| (*s).to_string()).collect();
    project.tick = tick
        .iter()
        .map(|system| kepler_project::SystemRef {
            block: "drift".into(),
            system: (*system).into(),
        })
        .collect();
    project.order = [Step::Ugas, Step::Physics, Step::Regions]
        .into_iter()
        .chain((0..tick.len()).map(Step::System))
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
fn a_wrong_session_changes_nothing_and_names_its_system() {
    let mut runtime = with_systems(&["Cheat"]).unwrap();
    runtime.tick().unwrap();
    let fair = Session {
        resets: 1,
        outcome: Some(Outcome {
            label: "fair".into(),
            players: vec![],
        }),
    };
    assert_eq!(runtime.session(), fair);
    assert!(runtime.take_failures().is_empty());
    assert!(fair.outcome.as_ref().unwrap().is_for(7), "for every player");
    runtime.tick().unwrap();
    assert_eq!(runtime.session(), fair);
    assert_eq!(
        runtime.take_failures(),
        [
            "tick 1: system Cheat: session.outcome is for player 99, who can't play",
            "tick 1: system Cheat: session.resets isn't a count: [0.5]",
        ]
    );
    let mut runtime = with_systems(&["Blank"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.session(), Session::default());
    assert_eq!(runtime.take_failures().len(), 1);
    assert_eq!(
        with_systems(&["Score"]).err(),
        Some(Error::NotAResource("session.outcome".into()))
    );
}

#[test]
fn an_outcome_cant_be_labelled_mine() {
    let mut runtime = with_systems(&["Mine"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.session(), Session::default());
    assert!(runtime.session().flags(Some(1)).is_empty());
    assert_eq!(runtime.take_failures().len(), 1);
}

#[test]
fn resets_count_only_as_far_as_each_is_exact() {
    let mut runtime = with_systems(&["Huge"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.session().resets, 0);
    assert_eq!(
        runtime.take_failures(),
        ["tick 0: system Huge: session.resets isn't a count: [9007199254740992.0]"]
    );
    let mut runtime = with_systems(&["Last"]).unwrap();
    runtime.tick().unwrap();
    let last = kepler_sdk::session::MAX_RESETS;
    assert_eq!(runtime.session().resets, last);
    assert!(runtime.take_failures().is_empty());
    runtime.tick().unwrap();
    assert_eq!(
        runtime.session().resets,
        last,
        "the reset past the last fails"
    );
    assert_eq!(runtime.take_failures().len(), 1);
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

fn height(runtime: &Runtime, instance: &str) -> f32 {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let entity = runtime.entity(instance).unwrap();
    physics.transform(entity).unwrap().position.y
}

fn across(runtime: &Runtime, instance: &str) -> f32 {
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let entity = runtime.entity(instance).unwrap();
    physics.transform(entity).unwrap().position.x
}

fn speed(runtime: &Runtime, instance: &str) -> f64 {
    let entity = runtime.entity(instance).unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    view.current(AttributeId::of("Speed")).unwrap()
}

#[test]
fn bodies_fall_move_and_rest_on_a_static_one() {
    let (_, mut runtime) = native();
    assert_eq!(height(&runtime, "thing-1"), 0.0);
    for _ in 0..30 {
        runtime.tick().unwrap();
    }
    assert!(height(&runtime, "thing-1") < -1.0, "the ball falls");
    assert!(across(&runtime, "thing-2") > 3.0, "the box keeps its push");
    assert_eq!(height(&runtime, "floor"), -10.0);
    for _ in 0..300 {
        runtime.tick().unwrap();
    }
    // On the floor, whose top is at -9.
    let rest = height(&runtime, "thing-1");
    assert!((rest + 8.5).abs() < 0.05, "the ball rests at {rest}");
    assert_eq!(height(&runtime, "floor"), -10.0);
    assert!(runtime.take_failures().is_empty());
}

#[test]
fn a_region_applies_its_effect_while_a_body_is_inside() {
    let (_, mut runtime) = native();
    let mut speeds = vec![];
    for _ in 0..120 {
        runtime.tick().unwrap();
        speeds.push(speed(&runtime, "thing-2"));
        // The ball never enters.
        assert_eq!(speed(&runtime, "thing-1"), 1.0);
    }
    let inside = speeds.iter().filter(|s| **s == 2.0).count();
    assert!(inside > 10, "{speeds:?}");
    // Before it enters, and after it leaves, the effect isn't there.
    assert_eq!(speeds[0], 1.0);
    assert_eq!(speeds[119], 1.0);
    let entered = speeds.iter().position(|s| *s == 2.0).unwrap();
    let left = entered + inside;
    assert!(speeds[entered..left].iter().all(|s| *s == 2.0));
    assert!(speeds[left..].iter().all(|s| *s == 1.0));
}

#[test]
fn the_project_can_name_the_place_of_each_engine_step() {
    // The regions before the physics see where the bodies were a tick before.
    let mut project = loaded();
    project.order = vec![Step::Regions, Step::Ugas, Step::System(0), Step::Physics];
    let mut late = start(&project);
    let mut usual = start(&loaded());
    assert_ne!(late.header(), usual.header());
    let mut differ = false;
    for _ in 0..40 {
        late.tick().unwrap();
        usual.tick().unwrap();
        differ |= speed(&late, "thing-2") != speed(&usual, "thing-2");
    }
    assert!(differ, "the region sees the body one tick later");
    assert_eq!(offset(&late), offset(&usual));
}

#[test]
fn a_body_or_region_that_physics_cannot_take_is_refused() {
    let mut project = loaded();
    project.bodies[0].shape = kepler_project::Shape::Sphere { radius: 1.0e-6 };
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    assert_eq!(
        Runtime::new(&project, scripts, SEED).err(),
        Some(Error::Body(
            "thing-1: a shape is too small, too large or too thin".into()
        ))
    );
    let mut project = loaded();
    project.bodies[0].placement = "nobody".into();
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    assert_eq!(
        Runtime::new(&project, scripts, SEED).err(),
        Some(Error::Body("nobody: no placement".into()))
    );
    let mut project = loaded();
    project.game.scenes[0].regions[0].origin = [1.0e9, 0.0, 0.0];
    let script = Script::native(kepler_runtime_test_drift::SCRIPT).unwrap();
    let scripts = BTreeMap::from([("drift".to_string(), (script, 1))]);
    assert!(matches!(
        Runtime::new(&project, scripts, SEED).err(),
        Some(Error::Region(why)) if why.starts_with("Warm: ")
    ));
}

/// A capsule rests on half its straight part plus its radius, a sphere region holds who is near
/// its centre, and a body starts turned as its placement.
#[test]
fn capsules_sphere_regions_and_turned_placements() {
    let mut project = loaded();
    project.bodies[0].shape = kepler_project::Shape::Capsule {
        length: 2.0,
        radius: 0.5,
    };
    // The ball's placement is 4 m from the centre.
    project.game.scenes[0].regions[0].shape = kepler_content::Shape::Sphere { radius: 5.0 };
    let turn = [0.0, 0.6, 0.0, 0.8];
    project.game.scenes[0].placements[1].rotation = Some(turn);
    let mut runtime = start(&project);
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let rotation = physics
        .transform(runtime.entity("thing-2").unwrap())
        .unwrap()
        .rotation;
    assert_eq!(
        [rotation.x, rotation.y, rotation.z, rotation.w],
        turn.map(|v| v as f32)
    );
    drop(physics);
    runtime.tick().unwrap();
    assert_eq!(speed(&runtime, "thing-1"), 2.0);
    for _ in 0..300 {
        runtime.tick().unwrap();
    }
    // The floor's top is at -9.
    let rest = height(&runtime, "thing-1");
    assert!((rest + 7.5).abs() < 0.05, "the capsule rests at {rest}");
}

#[test]
fn a_system_asks_where_bodies_are_and_what_is_near() {
    let mut runtime = with_systems(&["Look"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    let look = runtime.values("t.look").unwrap();
    assert_eq!(look[..4], [1.0; 4], "{look:?}");
    // The ball's surface, half a metre before its centre, after it fell a little.
    assert!((look[4] - 4.5).abs() < 0.01, "{look:?}");
    assert!((look[5] + 1.0).abs() < 0.01, "{look:?}");
    assert_eq!(look[6], 1.0);
    // The box started at x = 2 with 3 m/s.
    assert!(look[7] > 2.0 && look[7] < 2.1, "{look:?}");
    assert_eq!(look[8], 1.0);
    assert!((look[9] - 3.0).abs() < 0.1, "{look:?}");
    // The ray misses the floor below.
    assert_eq!(look[10], 2.0);
}

#[test]
fn a_question_about_an_entity_without_a_body_fails_clearly() {
    let mut runtime = with_systems(&["Lost", "Odd"]).unwrap();
    let before = runtime.world().entity_count();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("Lost: ") && failures[0].ends_with("has no body"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("a cone needs a direction"),
        "{failures:?}"
    );
    // The failed system changed nothing.
    assert_eq!(runtime.world().entity_count(), before);
    assert_eq!(runtime.values("t.look"), Some(vec![]));
}

/// The project with two more effects: `Chill` grants `State.Cold`, and `Line` waits in a queue.
fn with_a_tag(tick: &[&str]) -> Result<Runtime, Error> {
    use kepler_ugas::content::{Duration, EffectDef, ExecutionPolicy, Tag};
    let mut project = loaded();
    project.game.definitions.effects.push(EffectDef {
        name: "Chill".into(),
        duration: Duration::Infinite,
        granted_tags: vec![Tag::new("State.Cold")],
        ..EffectDef::default()
    });
    project.game.definitions.effects.push(EffectDef {
        name: "Line".into(),
        duration: Duration::Infinite,
        execution_policy: ExecutionPolicy::RunInSequence,
        ..EffectDef::default()
    });
    with_systems_of(project, tick)
}

#[test]
fn a_system_reads_attributes_and_applies_effects_and_tags() {
    let mut runtime = with_a_tag(&["Tend"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    // Each of the three bodies was under 1.5, and got one warmth: only its Current Value changed.
    let once = [2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0];
    assert_eq!(runtime.values("t.tend").unwrap(), once);
    for instance in ["thing-1", "thing-2", "floor"] {
        assert_eq!(speed(&runtime, instance), 2.0);
    }
    // None is under 1.5 now, so none gets more.
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(runtime.values("t.tend").unwrap()[..6], once[..6]);
}

#[test]
fn a_system_removes_effects_by_name() {
    let mut runtime = with_a_tag(&["Tend", "Cool"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(runtime.values("t.tend").unwrap(), [3.0]);
    assert_eq!(speed(&runtime, "thing-1"), 1.0);
}

#[test]
fn a_removed_effect_leaves_no_instance_waiting_in_its_queue() {
    let mut runtime = with_a_tag(&["Queue"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(runtime.values("t.tend").unwrap(), [2.0]);
    let entity = runtime.entity("thing-1").unwrap();
    let view = kepler_ugas::view(runtime.world(), entity).unwrap();
    assert_eq!(view.handles().count(), 0);
}

#[test]
fn a_system_removes_one_effect_by_its_handle_and_leaves_the_others() {
    let mut runtime = with_a_tag(&["ByHandle"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    // Each entity counts its own handles. Of two warmths one stays, so `Speed` is 1 + 1.
    assert_eq!(runtime.values("t.tend").unwrap(), [1.0, 2.0, 1.0, 2.0, 2.0]);
    let effects = |instance: &str| {
        let entity = runtime.entity(instance).unwrap();
        let view = kepler_ugas::view(runtime.world(), entity).unwrap();
        let handles: Vec<_> = view.handles().map(kepler_ugas::Handle::to_bits).collect();
        handles
    };
    // The second warmth stays, and the first line, which the second waited for.
    assert_eq!(effects("thing-1"), [2]);
    assert_eq!(effects("thing-2"), [1]);
}

#[test]
fn a_stale_handle_fails_clearly() {
    let mut runtime = with_a_tag(&["Stale"]).unwrap();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("Stale: "), "{failures:?}");
    assert!(
        failures[0].ends_with("has no effect with the handle `1`: it ended or went"),
        "{failures:?}"
    );
    // The failed system changed nothing: the body has no warmth.
    assert_eq!(speed(&runtime, "thing-1"), 1.0);
    assert_eq!(runtime.values("t.tend"), Some(vec![]));
}

#[test]
fn a_system_that_names_what_the_game_lacks_fails_clearly() {
    let failing = [
        "NoEffect",
        "NoRemoval",
        "NoAttribute",
        "NoTag",
        "NoTagToRead",
        "NoController",
    ];
    let mut runtime = with_a_tag(&failing).unwrap();
    let before = runtime.world().entity_count();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    let endings = [
        "the game has no effect `Frost`",
        "the game has no effect `Frost`",
        "has no attribute `Mood`",
        "no effect of the game grants the tag `State.Hot`",
        "the game has no tag `State.Hot`",
        "has no UGAS controller",
    ];
    assert_eq!(failures.len(), endings.len(), "{failures:?}");
    for ((failure, system), ending) in failures.iter().zip(failing).zip(endings) {
        assert!(failure.contains(&format!("{system}: ")), "{failure}");
        assert!(failure.ends_with(ending), "{failure}");
    }
    // The failed systems changed nothing.
    assert_eq!(runtime.world().entity_count(), before);
    assert_eq!(runtime.values("t.tend"), Some(vec![]));
}

#[test]
fn a_tag_that_no_effect_grants_needs_a_document() {
    let mut runtime = with_systems(&["Tend"]).unwrap();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert!(
        failures[0].ends_with("grants the tag `State.Cold`"),
        "{failures:?}"
    );
}

#[test]
fn a_system_moves_bodies() {
    let mut runtime = with_systems(&["Move"]).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    let look = runtime.values("t.look").unwrap();
    assert_eq!(
        look,
        [0.0, 10.0, 0.0, 0.0, 0.6, 0.0, 0.8, 0.0, 0.0, -2.0].map(|v| f64::from(v as f32))
    );
    // The physics of the world holds them, awake, for the next step.
    let physics = runtime.world().part::<Physics>(Physics::NAME);
    let mut bodies = physics.entities();
    bodies.sort_unstable();
    let ball = physics.transform(bodies[0]).unwrap().position;
    assert_eq!(ball.y, 10.0);
    assert_eq!(physics.velocity(bodies[1]).unwrap().z, -2.0);
    let spin = physics.angular_velocity(bodies[1]).unwrap();
    assert_eq!([spin.x, spin.y, spin.z], [0.0, 3.0, 0.0]);
    assert_eq!(physics.is_asleep(bodies[1]), Some(false));
}

#[test]
fn a_body_that_cant_move_fails_clearly_and_changes_nothing() {
    let mut runtime = with_systems(&["Still", "Ghost"]).unwrap();
    let pose = |runtime: &Runtime| {
        let physics = runtime.world().part::<Physics>(Physics::NAME);
        let mut bodies = physics.entities();
        bodies.sort_unstable();
        physics.transform(bodies[0]).unwrap().position
    };
    let before = runtime.world().entity_count();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 2, "{failures:?}");
    assert!(
        failures[0].contains("Still: ") && failures[0].ends_with("a static body doesn't move"),
        "{failures:?}"
    );
    assert!(
        failures[1].contains("Ghost: ") && failures[1].ends_with("has no body"),
        "{failures:?}"
    );
    assert!(pose(&runtime).y < 1.0, "the ball wasn't moved up");
    assert_eq!(runtime.world().entity_count(), before);
}

/// Who is inside the region of the test project.
fn inside(runtime: &Runtime) -> Vec<kepler_ecs::Entity> {
    use kepler_spatial::Regions;
    let regions = runtime.world().part::<Regions>(Regions::NAME);
    let id = regions.ids().next().unwrap();
    regions.inside(id).to_vec()
}

/// The speeds of `thing-2` after each of 120 ticks, and whether it was in the region.
fn crossing(runtime: &mut Runtime) -> Vec<(f64, bool)> {
    let box_ = runtime.entity("thing-2").unwrap();
    (0..120)
        .map(|_| {
            runtime.tick().unwrap();
            (speed(runtime, "thing-2"), inside(runtime).contains(&box_))
        })
        .collect()
}

#[test]
fn a_system_takes_a_body_out_of_a_region_and_keeps_it_out() {
    let mut runtime = start(&shunning());
    let seen = crossing(&mut runtime);
    assert!(runtime.take_failures().is_empty());
    // The effect went in the tick it came, and the box never was inside after a tick.
    assert!(seen.iter().all(|s| *s == (1.0, false)), "{seen:?}");
    let box_ = runtime.entity("thing-2").unwrap();
    let view = kepler_ugas::view(runtime.world(), box_).unwrap();
    assert_eq!(view.handles().count(), 0);
}

#[test]
fn a_body_taken_out_of_a_region_enters_again_unless_kept_out() {
    let mut runtime = with_systems(&["Leave"]).unwrap();
    let seen = crossing(&mut runtime);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert!(seen.iter().all(|s| *s == (1.0, false)), "{seen:?}");
    // The region took it in at each tick it was inside, and the system took it out each time.
    let left = runtime.values("t.left").unwrap()[0];
    assert!(left > 10.0, "{left}");
    let mut usual = start(&loaded());
    let inside = crossing(&mut usual).iter().filter(|s| s.1).count();
    assert_eq!(left, inside as f64);
}

#[test]
fn a_body_kept_out_enters_once_it_is_let_in() {
    let mut runtime = with_systems(&["Gate"]).unwrap();
    let seen = crossing(&mut runtime);
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    let mut usual = start(&loaded());
    let usual = crossing(&mut usual);
    let entered = usual.iter().position(|s| s.1).unwrap();
    let left = usual.iter().rposition(|s| s.1).unwrap();
    // It crosses the region while kept out, and is still inside when let in.
    assert!(entered < 40 && left > 40, "{entered}..{left}");
    assert!(seen[..=40].iter().all(|s| *s == (1.0, false)), "{seen:?}");
    // Let in after the regions of the 40th tick, the next update takes it in.
    assert_eq!(seen[41], (2.0, true));
    assert_eq!(seen[41..=left], usual[41..=left]);
    // Three bodies, each kept out the first time, then let in.
    let gate = runtime.values("t.gate").unwrap();
    assert_eq!(gate[1..], [1.0; 6]);
}

#[test]
fn leaving_the_regions_needs_an_entity_that_is_alive() {
    let mut runtime = with_systems(&["NoOne"]).unwrap();
    runtime.tick().unwrap();
    let failures = runtime.take_failures();
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("NoOne: "), "{failures:?}");
    assert!(failures[0].ends_with("isn't alive"), "{failures:?}");
    assert_eq!(runtime.values("t.left"), Some(vec![]));
}

#[test]
fn a_failed_removal_on_leaving_the_regions_fails_the_system() {
    use kepler_ugas::content::{ExecutionPolicy, Magnitude, Modifier, Operation, Period};
    let mut project = loaded();
    // The region's `Warmth` adds the largest number to the base of `Speed` as it starts. A second
    // one waits for it, and can't start once it goes: the base would not be finite.
    let mut effects = project.game.definitions.effects.iter_mut();
    let warmth = effects.find(|e| e.name == "Warmth").unwrap();
    warmth.execution_policy = ExecutionPolicy::RunInSequence;
    warmth.period = Some(Period {
        seconds: 1000.0,
        execute_on_application: true,
    });
    warmth.modifiers = vec![Modifier {
        attribute: AttributeId::of("Speed"),
        operation: Operation::Add,
        magnitude: Magnitude::Value(f64::MAX),
        channel: None,
    }];
    let mut runtime = with_systems_of(project, &["Pile"]).unwrap();
    let box_ = runtime.entity("thing-2").unwrap();
    let mut failures = Vec::new();
    for _ in 0..120 {
        runtime.tick().unwrap();
        failures = runtime.take_failures();
        if !failures.is_empty() {
            break;
        }
    }
    assert_eq!(failures.len(), 1, "{failures:?}");
    assert!(failures[0].contains("Pile: "), "{failures:?}");
    assert!(failures[0].contains("not be finite"), "{failures:?}");
    // The system changed nothing: the box is still inside, with the region's one `Warmth`.
    assert_eq!(runtime.values("t.left"), Some(vec![]));
    assert!(inside(&runtime).contains(&box_));
    let view = kepler_ugas::view(runtime.world(), box_).unwrap();
    assert_eq!(view.handles().count(), 1);
}

#[test]
fn the_next_update_forgets_an_entity_kept_out_that_is_gone() {
    let mut vanished = with_systems(&["Vanish"]).unwrap();
    let mut blinked = with_systems(&["Blink"]).unwrap();
    vanished.tick().unwrap();
    blinked.tick().unwrap();
    assert_eq!(vanished.take_failures(), Vec::<String>::new());
    let hash = |runtime: &Runtime| runtime.world().hash().unwrap();
    assert_ne!(hash(&vanished), hash(&blinked), "the mark is there");
    vanished.tick().unwrap();
    blinked.tick().unwrap();
    assert_eq!(hash(&vanished), hash(&blinked));
}
