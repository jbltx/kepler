//! Runs the neutral project in `tests/abilities`: the input actions of player 0 activate the
//! abilities granted with them on the entity with their `playerIndex`, and on no other. Where a
//! role `controls` an entity, input goes by the role that a player holds instead.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kepler_cook::{Cook, Store};
use kepler_project::{Project, Role, Step};
use kepler_replay::{Game, Recorder, play};
use kepler_runtime::{Actions, Input, Runtime, Seat};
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
            camera: None,
        },
        Role {
            name: "watcher".into(),
            seats: None,
            people: true,
            agents: true,
            sets: vec![],
            actions: vec![],
            controls: vec![],
            camera: None,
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

/// The abilities project with a role `lead` of 1 seat first, then `pilot`, which controls both
/// `mine` and `free` and has `seats`: its seats are players 1 and 2 with 2 seats.
fn numbered(seats: Option<u32>) -> Project {
    let mut project = by_role();
    let mut lead = project.roles[1].clone();
    (lead.name, lead.seats) = ("lead".into(), Some(1));
    project.roles[0].seats = seats;
    project.roles[0].controls = vec!["Bound".into()];
    project.roles.insert(0, lead);
    project
}

/// Each numbered seat of a role has the entity at its place, and keeps it when another one leaves.
#[test]
fn a_seat_keeps_its_entity_when_another_leaves() {
    let mut runtime = native(&numbered(Some(2)));
    let (mine, free) = (runtime.entity("mine"), runtime.entity("free"));
    assert_eq!(runtime.seat_entity(1), None, "no role yet");
    assert!(runtime.seat(0, Some("lead")));
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    assert_eq!(runtime.seat_entity(0), None, "its role controls nothing");
    assert_eq!(runtime.seat_entity(1), mine);
    assert_eq!(runtime.seat_entity(2), free);
    // Player 1 leaves: player 2 keeps what they drive.
    assert!(runtime.seat(1, None));
    assert_eq!(runtime.seat_entity(1), None);
    assert_eq!(runtime.seat_entity(2), free);
    // A new player 1 gets the first again.
    assert!(runtime.seat(1, Some("pilot")));
    assert_eq!(runtime.seat_entity(1), mine);
    assert_eq!(runtime.seat_entity(2), free);
    assert_eq!(runtime.seat_entity(kepler_runtime::MAX_PLAYERS), None);
}

/// A holder whose number is outside of the seats of the role, such as one who chose it, has the
/// first entity that no numbered seat has, by their numbers, and the first one if none is left.
#[test]
fn a_holder_outside_of_the_seats_takes_a_free_entity() {
    let mut runtime = native(&numbered(Some(2)));
    let (mine, free) = (runtime.entity("mine"), runtime.entity("free"));
    assert!(runtime.seat(2, Some("pilot")));
    assert!(runtime.seat(0, Some("pilot")));
    assert!(runtime.seat(4, Some("pilot")));
    assert_eq!(runtime.seat_entity(2), free);
    assert_eq!(
        runtime.seat_entity(0),
        mine,
        "the one that player 1 would have"
    );
    assert_eq!(runtime.seat_entity(4), mine, "none is left");
    assert!(runtime.seat(1, Some("pilot")));
    assert_eq!(runtime.seat_entity(1), mine, "a numbered seat goes first");
    assert_eq!(runtime.seat_entity(0), mine, "none is left");
}

/// A role without a limit has the numbers from its first seat on, and a role after it has none.
#[test]
fn a_role_without_a_limit_has_the_numbers_from_its_first_on() {
    let mut project = numbered(None);
    let mut after = project.roles[1].clone();
    (after.name, after.seats) = ("after".into(), Some(1));
    project.roles.push(after);
    let mut runtime = native(&project);
    let (mine, free) = (runtime.entity("mine"), runtime.entity("free"));
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    assert!(runtime.seat(3, Some("pilot")));
    assert_eq!(runtime.seat_entity(1), mine);
    assert_eq!(runtime.seat_entity(2), free);
    assert_eq!(runtime.seat_entity(3), mine, "past its entities");
    assert!(runtime.seat(0, Some("after")));
    assert!(runtime.seat(4, Some("after")));
    assert_eq!(runtime.seat_entity(0), mine, "no numbered seat");
    assert_eq!(runtime.seat_entity(4), free);
}

/// Where input goes by `playerIndex`, a player's entity is the one of their `playerIndex`, with a
/// seat or without.
#[test]
fn without_roles_that_control_the_entity_is_that_of_the_player_index() {
    let mut runtime = native(&project());
    let mine = runtime.entity("mine");
    assert_eq!(runtime.seat_entity(0), mine);
    assert!(runtime.seat(0, None));
    assert_eq!(runtime.seat_entity(0), mine);
    assert_eq!(runtime.seat_entity(1), None);
    assert_eq!(runtime.player_of(mine.unwrap()), Some(0));
    assert_eq!(runtime.player_of(runtime.entity("free").unwrap()), None);
}

/// A holder who moves on to another entity when a numbered holder joins starts its edges again: the
/// release of a press on the first entity activates nothing on the second.
#[test]
fn a_holder_who_moves_on_starts_the_edges_again() {
    let mut runtime = native(&numbered(Some(2)));
    let (mine, free) = (runtime.entity("mine"), runtime.entity("free"));
    assert!(runtime.seat(0, Some("pilot")));
    assert_eq!(runtime.seat_entity(0), mine);
    runtime.input(&press(0, &["Let"])).unwrap();
    runtime.tick().unwrap();
    assert!(runtime.seat(1, Some("pilot")));
    assert_eq!(runtime.seat_entity(0), free, "it moved on");
    runtime.tick().unwrap();
    assert_eq!(count(&runtime, "free", "Lets"), 0.0);
    assert_eq!(count(&runtime, "mine", "Lets"), 0.0);
}

/// Nothing fires on an entity that a system despawned, also the release of a press it got.
#[test]
fn nothing_fires_on_a_despawned_entity() {
    let mut runtime = native(&by_role());
    let mine = runtime.entity("mine").unwrap();
    assert!(runtime.seat(0, Some("pilot")));
    runtime.input(&press(0, &["Let"])).unwrap();
    runtime.tick().unwrap();
    assert!(runtime.world_mut().despawn(mine));
    runtime.tick().unwrap();
    runtime.input(&press(0, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(runtime.take_failures(), Vec::<String>::new());
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
    assert_eq!(runtime.seat_entity(0), None);
}

/// Where input goes by `playerIndex`, a seat changes no edge: an action held across it is let go as
/// usual.
#[test]
fn a_seat_keeps_the_edges_where_input_goes_by_player_index() {
    let mut project = project();
    project.roles = vec![by_role().roles[1].clone()];
    let mut runtime = native(&project);
    runtime.input(&press(0, &["Let"])).unwrap();
    runtime.tick().unwrap();
    assert!(runtime.seat(0, Some("watcher")));
    runtime.tick().unwrap();
    assert_eq!(count(&runtime, "mine", "Lets"), 1.0);
}

/// The input of a seat activates the abilities of the entity of that seat only, as its camera and
/// systems see it, also where its role controls more.
#[test]
fn input_goes_to_the_entity_of_the_seat() {
    let mut runtime = native(&numbered(Some(2)));
    assert!(runtime.seat(1, Some("pilot")));
    assert!(runtime.seat(2, Some("pilot")));
    runtime.input(&press(1, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "mine"), [2.0, 1.0, 0.0, 0.0]);
    assert_eq!(counts(&runtime, "free"), [3.0, 0.0, 0.0, 0.0]);
    runtime.input(&press(2, &["Zap"])).unwrap();
    runtime.tick().unwrap();
    assert_eq!(counts(&runtime, "free"), [2.0, 1.0, 0.0, 0.0]);
}

/// A runtime whose inputs are seats as well as actions, as the run of a server records them.
struct Served(Runtime);

impl Game for Served {
    const NAME: &'static str = Runtime::NAME;
    type Input = Input;
    type Error = kepler_runtime::Error;

    fn input(&mut self, input: &Input) -> Result<(), Self::Error> {
        self.0.apply(input)
    }

    fn tick(&mut self) -> Result<(), kepler_ecs::Error> {
        self.0.tick()
    }

    fn world(&self) -> &kepler_ecs::World {
        self.0.world()
    }

    fn world_mut(&mut self) -> &mut kepler_ecs::World {
        self.0.world_mut()
    }
}

fn seat(player: u32, role: Option<&str>) -> Input {
    Input::Seat(Seat {
        seat: player,
        role: role.map(str::to_owned),
    })
}

/// The entity that a role `controls` and no `playerIndex` names gets the role holder's input once
/// a seat input gives the role, and a replay of those inputs gives the same hashes.
#[test]
fn a_seat_is_an_input_that_a_replay_plays_again() {
    let project = by_role();
    let runtime = native(&project);
    let header = runtime.header();
    let mut recorder = Recorder::new(Served(runtime), header, 4);
    let mut hashes = vec![];
    for tick in 0..30 {
        match tick {
            2 => recorder.input(seat(0, Some("pilot"))).unwrap(),
            20 => recorder.input(seat(0, None)).unwrap(),
            _ => {}
        }
        if tick % 7 == 3 {
            recorder.input(press(0, &["Zap"]).into()).unwrap();
        }
        recorder.advance(1).unwrap();
        hashes.push(recorder.game().world().hash().unwrap());
    }
    let (replay, played) = recorder.finish().unwrap();
    // Zaps at ticks 3, 10 and 17, with the pilot's seat; none at 24, after it ended.
    assert_eq!(counts(&played.0, "mine"), [0.0, 3.0, 0.0, 0.0]);
    assert_eq!(counts(&played.0, "free"), [3.0, 0.0, 0.0, 0.0]);
    let fresh = || Served(native(&project));
    let again = play(&replay, fresh(), fresh).unwrap();
    assert_eq!(again.world().hash().unwrap(), hashes[29]);
}

/// A seat for a player who can't play, or a role the project lacks, changes nothing.
#[test]
fn a_seat_the_project_cant_give_is_refused() {
    let mut runtime = native(&by_role());
    let before = runtime.world().hash().unwrap();
    let max = kepler_runtime::MAX_PLAYERS;
    let refused = runtime.apply(&seat(max, Some("pilot"))).unwrap_err();
    assert_eq!(refused, kepler_runtime::Error::NoPlayer(max));
    let refused = runtime.apply(&seat(0, Some("nobody"))).unwrap_err();
    assert_eq!(refused, kepler_runtime::Error::NoRole("nobody".into()));
    assert_eq!(refused.to_string(), "the project has no role named nobody");
    assert_eq!(runtime.world().hash().unwrap(), before);
    let refused = runtime.apply(&press(0, &["Nothing"]).into()).unwrap_err();
    assert_eq!(refused, kepler_runtime::Error::NoAction("Nothing".into()));
    assert_eq!(runtime.apply(&seat(0, Some("pilot"))), Ok(()));
    assert_ne!(runtime.world().hash().unwrap(), before);
}

/// Players send actions as JSON, as before there were seats. A replay, which doesn't describe
/// itself, names which input it holds.
#[test]
fn an_input_is_bare_in_json_and_named_in_a_replay() {
    let actions: Input = press(1, &["Zap"]).into();
    let json = serde_json::to_string(&actions).unwrap();
    assert_eq!(json, r#"{"player":1,"values":{"Zap":1.0}}"#);
    assert_eq!(serde_json::from_str::<Input>(&json).unwrap(), actions);
    let given = seat(2, Some("pilot"));
    let json = serde_json::to_string(&given).unwrap();
    assert_eq!(json, r#"{"seat":2,"role":"pilot"}"#);
    assert_eq!(serde_json::from_str::<Input>(&json).unwrap(), given);
    let neither = [
        r#"{"player":1}"#,
        r#"{"values":{}}"#,
        r#"{"role":"pilot"}"#,
        r#"{"player":1,"values":{},"seat":1}"#,
        r#"{"player":1,"values":{},"role":"pilot"}"#,
        r#"{"player":1,"seat":1}"#,
        r#"{"values":{},"seat":1}"#,
    ];
    for json in neither {
        assert!(serde_json::from_str::<Input>(json).is_err(), "{json}");
    }
    let watcher: Input = serde_json::from_str(r#"{"seat":3}"#).unwrap();
    assert_eq!(watcher, seat(3, None));
    for input in [actions, given, seat(0, None)] {
        let mut bytes = kepler_ecs::codec::Writer::new();
        bytes.value(&input).unwrap();
        let bytes = bytes.into_bytes();
        let mut reader = kepler_ecs::codec::Reader::new(&bytes);
        assert_eq!(reader.value::<Input>().unwrap(), input);
    }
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
/// `controls` an entity: nothing for input to route to. Its roles add only who holds them, which
/// decides the actions that each peer takes from whom.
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
    let mut parts = start(&with).world().part_hashes().unwrap();
    assert!(parts.remove("runtime.seated").is_some());
    assert_eq!(parts, start(&without).world().part_hashes().unwrap());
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

/// The roles, the actions each may send and the entities each controls are part of the content: a
/// replay made with other roles says so in its header.
#[test]
fn the_header_changes_with_what_a_role_controls() {
    let project = by_role();
    let mut other = project.clone();
    other.roles[0].controls = vec!["free".into()];
    assert_ne!(
        native(&project).header().content,
        native(&other).header().content
    );
    // A role that controls nothing counts too, with the actions it may send: the world holds the
    // seats, and the actions decide which pads count.
    let mut plain = self::project();
    plain.roles = vec![project.roles[1].clone()];
    let content = |project: &Project| native(project).header().content;
    let mut none = plain.clone();
    none.roles.clear();
    assert_ne!(content(&plain), content(&none));
    let mut more = plain.clone();
    more.roles[0].actions.push("Zap".into());
    assert_ne!(content(&plain), content(&more));
    let mut renamed = plain.clone();
    renamed.roles[0].name = "other".into();
    assert_ne!(content(&plain), content(&renamed));
    // An action named twice, by a set and by the role, is one action: the same content.
    let mut twice = plain.clone();
    let first = more.roles[0].actions.last().cloned().unwrap();
    twice.roles[0].actions.push(first.clone());
    twice.roles[0].actions.push(first);
    assert_eq!(content(&more), content(&twice));
}
