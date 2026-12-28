//! Agents play arena through the hub, with the real programs.

mod support;

use std::sync::Arc;

use kepler_arena::{Arena, DOCUMENTS, Input, Setup};
use kepler_replay::Game;
use serde_json::{Value, json};
use support::{ARENA, Agent, Hub, Project, events};

const CAST: &str = "playtests/cast-fireball.json";
const HEALTH: &str = "entities/arena_scene.yaml#/placements/1/attributeOverrides/Health";
const REGIONS: &str = "entities/arena_scene.yaml#/regions/-";
const DAMAGE: &str = "entities/damage_by_level_curve.yaml#/points/0/out";

fn project() -> (Project, Hub) {
    let project = Project::arena_of_m1();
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

    // Arena's own playtest still has the old numbers. The answer says where, and what they are now.
    let (code, answer) = ada.run(&["submit", "a stronger fireball"]);
    assert_eq!(code, 6);
    let problems = answer["reply"]["outcome"]["problems"].as_array().unwrap();
    let paths: Vec<_> = problems
        .iter()
        .map(|p| p["path"].as_str().unwrap())
        .collect();
    let goblin = [2, 12, 23].map(|i| format!("{CAST}#/steps/{i}/attributes/Health"));
    assert_eq!(paths, goblin);
    let first = problems[0]["message"].as_str().unwrap();
    assert!(
        first.starts_with("at tick 0, this is 70, and the playtest expects 60"),
        "{first}"
    );
    assert!(
        problems[1]["message"]
            .as_str()
            .unwrap()
            .contains("this is 30")
    );
    assert!(
        project
            .text("entities/arena_scene.yaml")
            .contains("Health: 60")
    );
    // She means it, so she changes them in the same workspace.
    let expect = |values: [i32; 3]| {
        let set = |(path, value)| json!({ "do": "set", "path": path, "value": value });
        Value::from_iter(goblin.iter().zip(values).map(set))
    };
    change(&ada, &base, &[], expect([70, 30, 30]), "the new numbers");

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
    // Now her numbers are the ones that his goblin breaks.
    assert_eq!(bob.run(&["submit", "lava on the left"]).0, 6);
    change(
        &bob,
        &outcome["revision"],
        &[],
        expect([71, 31, 31]),
        "one more point",
    );
    bob.ok(&["submit", "lava on the left"]);

    // What is merged is what he tried, so nothing has to run again.
    let merged = passes(&ada, &walk_left(burnt));
    assert_eq!(merged["reused"], true);
    assert_eq!(merged["report"], tried["report"]);
    let (_, log) = ada.send("call", &json!({ "type": "log", "after": 0, "limit": 200 }));
    let entries = log["reply"]["entries"].as_array().unwrap();
    let played = entries.iter().map(|entry| &entry["event"]);
    let (own, played): (Vec<_>, Vec<_>) = played
        .filter(|event| event["type"] == "played")
        .partition(|event| !event["document"].is_null());
    // The three of arena ran at each of the four submits that didn't conflict.
    assert_eq!(own.len(), 12);
    assert_eq!(
        own.iter()
            .filter(|event| !event["failure"].is_null())
            .count(),
        2
    );
    let failed = |event: &&&Value| !event["failure"].is_null();
    assert_eq!((played.len(), played.iter().filter(failed).count()), (8, 2));
    let hashes: Vec<_> = played[6..]
        .iter()
        .map(|e| (&e["content"], &e["hash"]))
        .collect();
    assert_eq!(hashes[0], hashes[1]);
    assert!(events(&log["reply"]["entries"]).contains(&"merged"));

    // In the files, only the lines that they changed are different.
    let changes = |file: &str| {
        let (old, new) = (
            std::fs::read_to_string(ARENA.join(file)).unwrap(),
            project.text(file),
        );
        let lines = |text: &str| text.lines().map(ToOwned::to_owned).collect::<Vec<_>>();
        let (old, new) = (lines(&old), lines(&new));
        let missing = |from: &[String], other: &[String]| {
            let missing = from.iter().filter(|line| !other.contains(line));
            missing.cloned().collect::<Vec<_>>()
        };
        (
            missing(&old, &new),
            missing(&new, &old),
            new.len() - old.len(),
        )
    };
    let one = |line: &str| vec![line.to_owned()];
    assert_eq!(
        changes("entities/damage_by_level_curve.yaml"),
        (
            one("  - { in: 1, out: 25 }"),
            one("  - { in: 1, out: 40 }"),
            0
        )
    );
    let (gone, new, added) = changes("entities/arena_scene.yaml");
    assert_eq!((gone, added), (one("      Health: 60"), 8));
    assert!(new.contains(&"      Health: 71".into()), "{new:?}");
}

/// Several YAML documents in one file are an array. A comment by hand is no edit, so the revision stays.
#[test]
fn a_file_with_several_documents_is_an_array() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    let armor = "entities/arena_controllers.yaml#/1/attributeSets/1/attributes/0/baseValue";
    let read = ada.ok(&["read", armor])["reply"].clone();
    assert_eq!(read["values"][0]["value"], 5.0);
    let first = passes(&ada, &cast(35.0));

    let file = "entities/arena_controllers.yaml";
    let text = project.text(file).replace("# These are", "# Those are");
    std::fs::write(project.root.join(file), text + "# the end\n").unwrap();
    let again = passes(&ada, &cast(35.0));
    assert_eq!(again["revision"], first["revision"]);
    assert_eq!(again["report"], first["report"]);

    let harder = json!([{ "do": "set", "path": armor, "value": 6 }]);
    ada.ok(&["fork"]);
    change(&ada, &read["revision"], &[], harder, "a harder goblin");
    // Armor isn't in the damage yet, so all of arena's playtests still pass.
    ada.ok(&["submit", "a harder goblin"]);
    let text = project.text(file);
    assert!(text.contains("# Those are") && text.ends_with("# the end\n"));
    assert!(text.contains("baseValue: 6\n"), "{text}");
    assert_eq!(passes(&ada, &cast(35.0))["reused"], false);
}

/// The hub reads the same values in both files, but the game refuses the second one.
#[test]
fn a_result_is_not_reused_for_files_that_the_game_reads_in_another_way() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    let is_refused = |why: &str| {
        let (code, reply) = play(&ada, &cast(35.0));
        assert_eq!((code, &reply["type"]), (1, &json!("unplayable")), "{reply}");
        assert!(reply["problems"].to_string().contains(why), "{reply}");
    };

    // Two documents, and one that is an array of both.
    passes(&ada, &cast(35.0));
    let file = "entities/arena_controllers.yaml";
    let stream = project.text(file);
    let both = ada.ok(&["read", file])["reply"]["values"][0]["value"].clone();
    assert_eq!(both.as_array().unwrap().len(), 2);
    project.write(file, &both);
    is_refused("arena_controllers.yaml");
    std::fs::write(project.root.join(file), stream).unwrap();

    // `1e16` is a number in JSON. YAML 1.1 takes it for text, so the game wants it in another way.
    let (yaml, json) = (
        "entities/damage_by_level_curve.yaml",
        "entities/damage_by_level_curve.json",
    );
    let mut curve = ada.ok(&["read", yaml])["reply"]["values"][0]["value"].clone();
    curve["points"][2]["out"] = json!(1e16);
    std::fs::remove_file(project.root.join(yaml)).unwrap();
    project.write(json, &curve);
    passes(&ada, &cast(35.0));
    std::fs::rename(project.root.join(json), project.root.join(yaml)).unwrap();
    is_refused("damage_by_level_curve.yaml");
}

/// The hub, its player and names for the inputs change nothing in the game.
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
    let effect = "entities/arena_scene.yaml#/regions/0/appliedEffects/0";
    let wrong = json!([{ "do": "set", "path": effect, "value": "LavaBrunEffect" }]);
    ada.ok(&["fork"]);
    change(&ada, &base, &[], wrong, "a typo");
    let (code, reply) = play(&ada, &json!([]));
    assert_eq!((code, &reply["type"]), (1, &json!("unplayable")));
    let problem = reply["problems"][0]["untrustedText"].as_str().unwrap();
    assert!(
        problem.contains(effect) && problem.contains("LavaBrunEffect"),
        "{problem}"
    );
    // And it can't get into the project.
    let (code, answer) = ada.run(&["submit", "a typo"]);
    assert_eq!(
        (code, &answer["reply"]["problems"]),
        (1, &reply["problems"])
    );
    assert!(!project.text("entities/arena_scene.yaml").contains("Brun"));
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
