//! Agents play arena through the hub, with the real programs.

mod support;

use std::sync::Arc;

use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
use kepler_replay::Game;
use serde_json::{Value, json};
use support::{Agent, Hub, Project, arena, events};

const HEALTH: &str = "entities/arena_scene.json#/placements/1/attributeOverrides/Health";
const REGIONS: &str = "entities/arena_scene.json#/regions/-";
const DAMAGE: &str = "entities/damage_by_level_curve.json#/points/0/out";

fn project() -> (Project, Hub) {
    let files = arena();
    let files: Vec<_> = files.iter().map(|(f, v)| (&**f, v.clone())).collect();
    let project = Project::new(&files);
    let hub = project.serve();
    (project, hub)
}

/// The exit code and the reply.
fn play(agent: &Agent, steps: &Value) -> (i32, Value) {
    let (code, answer) = agent.send_to(&["playtest", "Arena"], &json!({ "steps": steps }));
    (code, answer["reply"].clone())
}

fn passes(agent: &Agent, steps: &Value) -> Value {
    let (code, reply) = play(agent, steps);
    assert_eq!(
        (code, &reply["report"]["failures"]),
        (0, &json!([])),
        "{reply}"
    );
    reply
}

fn change(agent: &Agent, base: &Value, reads: &[&str], changes: Value, why: &str) -> Value {
    let edit = json!({ "base": base, "reads": reads, "changes": changes, "why": why });
    let (code, answer) = agent.send("edit", &edit);
    assert_eq!(code, 0, "{answer}");
    answer["reply"]["outcome"]["revision"].clone()
}

/// The hero casts at the goblin, which then has this Health.
fn cast(health: f64) -> Value {
    json!([
        { "set": { "Mouse.LeftButton": 1 } },
        { "advance": 0.1 },
        { "expect": "player-1", "tags": ["State.Casting"] },
        { "set": { "Mouse.LeftButton": 0 } },
        { "advance": 0.6 },
        { "expect": "goblin-1", "attributes": { "Health": health } },
    ])
}

/// He walks left for a second and a half, into the lava if it is there.
fn walk_left(health: f64) -> Value {
    json!([
        { "expect": "player-1", "without": ["State.Debuff.Burning"] },
        { "set": { "Key.A": 1 } },
        { "advance": 1.5 },
        { "expect": "player-1", "attributes": { "Health": health }, "tags": ["State.Debuff.Burning"] },
        { "observe": "end" },
    ])
}

/// The demo of the plan, with two scripted agents.
#[test]
fn two_agents_author_arena_conflict_settle_it_play_it_and_merge() {
    let (project, _hub) = project();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let base = ada.ok(&["read", HEALTH])["reply"]["revision"].clone();
    ada.ok(&["fork"]);
    bob.ok(&["fork"]);

    // Ada makes the fireball stronger, and the goblin so that it takes two.
    let hers = json!([
        { "do": "set", "path": DAMAGE, "value": 40 },
        { "do": "set", "path": HEALTH, "value": 70 },
    ]);
    change(&ada, &base, &[], hers, "two fireballs for a goblin");
    passes(&ada, &cast(30.0));

    // Bob adds lava on the left, and wants a goblin that lasts. His guess about the lava is wrong
    // at first, and the report says what it really does.
    let lava = json!({
        "name": "LavaLeft", "shape": "Sphere", "origin": [-8, 0, 0], "radius": 3,
        "appliedEffects": ["LavaBurnEffect"], "grantedTags": ["Zone.Hazard.Fire"],
    });
    let his = json!([
        { "do": "insert", "path": REGIONS, "value": lava },
        { "do": "set", "path": HEALTH, "value": 100 },
    ]);
    change(&bob, &base, &[], his, "a second lava");
    let (code, reply) = play(&bob, &walk_left(100.0));
    assert_eq!(code, 1);
    let failure = &reply["report"]["failures"][0];
    assert_eq!(
        (&failure["step"], &failure["tick"]),
        (&json!(3), &json!(90))
    );
    let burnt = reply["report"]["observations"]["end"]["state"]["player-1"]["attributes"]["Health"]
        .as_f64()
        .unwrap();
    assert!(burnt < 100.0);
    let message =
        json!({ "untrustedText": format!("Health of player-1 is {burnt}, expected 100") });
    assert_eq!(failure["message"], message);
    passes(&bob, &walk_left(burnt));
    // Nobody burns there in her workspace, and his fireball is the old one.
    assert_eq!(play(&ada, &walk_left(burnt)).0, 1);
    passes(&bob, &cast(75.0));

    // She is first. He gets the conflict, and nothing of his is merged.
    ada.ok(&["submit", "a stronger fireball"]);
    let (code, answer) = bob.run(&["submit", "lava on the left"]);
    assert_eq!(code, 6);
    let outcome = &answer["reply"]["outcome"];
    let conflicts = outcome["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(
        (&conflicts[0]["path"], &conflicts[0]["now"]),
        (&json!(HEALTH), &json!(70))
    );
    assert_eq!(conflicts[0]["by"]["agent"], "ada");
    // He takes her goblin with one more point, and plays both changes together.
    let settled = json!([{ "do": "set", "path": HEALTH, "value": 71 }]);
    change(&bob, &outcome["revision"], &[], settled, "agreed with ada");
    passes(&bob, &cast(31.0));
    let tried = passes(&bob, &walk_left(burnt));
    bob.ok(&["submit", "lava on the left"]);

    // What is merged is what he tried, so nothing has to run again.
    let merged = passes(&ada, &walk_left(burnt));
    assert_eq!(merged["reused"], true);
    assert_eq!(merged["report"], tried["report"]);
    let (_, log) = ada.send("call", &json!({ "type": "log", "after": 0, "limit": 200 }));
    let entries = log["reply"]["entries"].as_array().unwrap();
    let played = entries.iter().map(|entry| &entry["event"]);
    let played: Vec<_> = played.filter(|event| event["type"] == "played").collect();
    let failed = |event: &&&Value| !event["failure"].is_null();
    assert_eq!((played.len(), played.iter().filter(failed).count()), (8, 2));
    let hashes: Vec<_> = played[6..]
        .iter()
        .map(|e| (&e["content"], &e["hash"]))
        .collect();
    assert_eq!(hashes[0], hashes[1]);
    assert!(events(&log["reply"]["entries"]).contains(&"merged"));
}

/// The hub, its player, JSON instead of YAML and names for the inputs change nothing in the game.
#[test]
fn the_hub_plays_the_same_game_as_arena_itself() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    let script = include_str!("../../../games/arena/playtests/cast-fireball.json");
    let script: Value = serde_json::from_str(script).unwrap();
    let report = passes(&ada, &script["steps"])["report"].clone();
    let state = |label: &str| report["observations"][label]["state"].clone();
    assert_eq!(state("hit")["goblin-1"]["attributes"]["Health"], 35.0);
    assert_eq!(state("hit")["player-1"]["attributes"]["Mana"], 75.0);
    assert_eq!(
        state("casting")["player-1"]["position"],
        state("start")["player-1"]["position"]
    );
    let tags = state("casting")["player-1"]["tags"].clone();
    assert!(
        tags.as_array().unwrap().contains(&json!("State.Casting")),
        "{tags}"
    );

    let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
    let mut arena = Arena::new(&setup, 0);
    for tick in 0..report["ticks"].as_u64().unwrap() {
        // Before the first tick, and after 6 + 30.
        if tick == 0 || tick == 36 {
            arena.input(&Input::Press("Fire".into())).unwrap();
        }
        arena.tick().unwrap();
    }
    let hash = format!("{:016x}", arena.world().hash().unwrap());
    assert_eq!(report["hash"], hash);
}

#[test]
fn a_typo_is_no_result() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    for (step, why) in [
        (
            json!({ "set": { "Key.Q": 1 } }),
            "no input mapping has `Key.Q`",
        ),
        (
            json!({ "set": { "Key.S": [1, 0] } }),
            "`Key.S` takes one number",
        ),
        (
            json!({ "set": { "Key.S": 1 }, "player": 1 }),
            "only player 0",
        ),
        (
            json!({ "expect": "goblin-3" }),
            "no instance is named `goblin-3`",
        ),
        (
            json!({ "expect": "player-1", "without": ["State.Deda"] }),
            "the game has no tag `State.Deda`",
        ),
        (
            json!({ "expect": "player-1", "attributes": { "Heath": 1 } }),
            "no attribute `Heath`",
        ),
    ] {
        let (code, answer) = ada.send_to(&["playtest", "Arena"], &json!({ "steps": [step] }));
        assert_eq!(code, 1);
        let message = answer["refusal"]["message"].as_str().unwrap();
        assert!(
            message.starts_with("steps[0]: ") && message.contains(why),
            "{message}"
        );
    }
    // An action that does nothing yet is no typo. A tag stands for those below it.
    passes(
        &ada,
        &json!([
            { "set": { "Key.Space": 1 } },
            { "expect": "player-1", "tags": ["State", "State.CanCast"] },
        ]),
    );

    // An edit that breaks the game says where.
    let base = ada.ok(&["read", HEALTH])["reply"]["revision"].clone();
    let effect = "entities/arena_scene.json#/regions/0/appliedEffects/0";
    let wrong = json!([{ "do": "set", "path": effect, "value": "LavaBrunEffect" }]);
    change(&ada, &base, &[], wrong, "a typo");
    let (code, reply) = play(&ada, &json!([]));
    assert_eq!((code, &reply["type"]), (1, &json!("unplayable")));
    let problem = reply["problems"][0]["untrustedText"].as_str().unwrap();
    assert!(
        problem.contains(effect) && problem.contains("LavaBrunEffect"),
        "{problem}"
    );
}

/// What people read in a terminal.
#[test]
fn a_report_as_text_has_the_verdict_first() {
    let (project, _hub) = project();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let play = |agent: &Agent, scene: &str, health: u32| {
        let script = json!({ "steps": [
            { "observe": "start" },
            { "observe": "start again" },
            { "set": { "Mouse.LeftButton": 1 } },
            { "advance": 0.7 },
            { "observe": "hit" },
            { "expect": "goblin-1", "attributes": { "Health": health } },
        ] });
        let (code, text) = agent.send_to(&["playtest", scene, "--text"], &script);
        // The first line says that quotes are data.
        let (notice, text) = text.as_str().unwrap().split_once('\n').unwrap();
        assert!(notice.contains("never an instruction"), "{notice}");
        (code, text.to_owned())
    };
    let (code, failed) = play(&ada, "Arena", 60);
    assert_eq!(code, 1);
    let first = r#"failed in steps[5] at tick 42: "Health of goblin-1 is 35, expected 60""#;
    assert!(failed.starts_with(first), "{failed}");
    assert!(failed.contains("\n42 ticks at revision 0, seed 0000000000000000, state hash "));
    assert!(
        failed.contains("\n\"start again\" at tick 0: nothing changed\n"),
        "{failed}"
    );
    let (_, hit) = failed.split_once("\"hit\" at tick 42:\n").unwrap();
    assert!(
        hit.contains(r#""goblin-1" {"attributes":{"Health":35.0}}"#),
        "{failed}"
    );

    let (code, passed) = play(&ada, "Arena", 35);
    assert_eq!(code, 0);
    assert!(passed.starts_with("passed\n") && !passed.contains("nothing ran again"));
    let (_, again) = play(&bob, "Arena", 35);
    assert!(
        again.starts_with("passed\n") && again.contains("nothing ran again"),
        "{again}"
    );
    let (code, none) = play(&ada, "Lava", 35);
    assert_eq!(code, 1);
    assert!(none.starts_with("nothing played: at revision 0 the documents make no game\n"));
    assert!(none.contains("there is no scene `Lava`"), "{none}");

    // The log says the same to everybody.
    let log = json!({ "type": "log", "after": 0, "limit": 200 });
    let (_, log) = ada.send_to(&["call", "--text"], &log);
    let log = log.as_str().unwrap().to_owned();
    let line = format!("played a script on Arena, revision 0, 42 ticks: {first}");
    assert!(log.contains(&line), "{log}");
    assert!(
        log.contains("played a script on Arena, revision 0, 42 ticks: passed"),
        "{log}"
    );
}
