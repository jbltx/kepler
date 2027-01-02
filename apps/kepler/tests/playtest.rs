//! Agents play a project through the hub, with the real programs: `kepler hub player` runs the
//! neutral project of `tests/projects/still` through the runtime.

mod support;

use serde_json::{Value, json};
use support::{Agent, Hub, Project, STILL_PLAYTEST, events};

/// The Speed that each thing starts with. The file has several documents, so the hub reads an array.
const SPEED: &str = "entities/field.yaml#/0/attributes/0/defaultBaseValue";
const CONTROLLER: &str = "entities/field.yaml#/2/placements/1/controller";

fn project() -> (Project, Hub) {
    let project = Project::still();
    let hub = project.serve();
    (project, hub)
}

/// The exit code and the reply.
fn play(agent: &Agent, steps: &Value) -> (i32, Value) {
    let (code, answer) = agent.send_to(&["playtest", "Field"], &json!({ "steps": steps }));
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

fn change(agent: &Agent, base: &Value, changes: Value, why: &str) -> Value {
    let edit = json!({ "base": base, "reads": [], "changes": changes, "why": why });
    let (code, answer) = agent.send("edit", &edit);
    assert_eq!(code, 0, "{answer}");
    answer["reply"]["outcome"]["revision"].clone()
}

/// A player pushes for a second. Then thing-1 has this Speed.
fn push(speed: f64) -> Value {
    json!([
        { "observe": "start" },
        { "set": { "Push": 1 } },
        { "advance": 1 },
        { "observe": "end" },
        { "expect": "thing-1", "attributes": { "Speed": speed }, "tags": ["State.Still"] },
    ])
}

#[test]
fn two_agents_tune_a_project_conflict_play_it_and_merge() {
    let (project, _hub) = project();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let base = ada.ok(&["read", SPEED])["reply"]["revision"].clone();
    ada.ok(&["fork"]);
    bob.ok(&["fork"]);

    change(
        &ada,
        &base,
        json!([{ "do": "set", "path": SPEED, "value": 2 }]),
        "faster",
    );
    let tried = passes(&ada, &push(2.0));
    let state = &tried["report"]["observations"]["end"]["state"];
    assert_eq!(state["thing-2"]["attributes"]["Speed"], 2.0, "{state}");
    change(
        &bob,
        &base,
        json!([{ "do": "set", "path": SPEED, "value": 3 }]),
        "faster still",
    );
    // His workspace has his own number.
    let (code, reply) = play(&bob, &push(2.0));
    assert_eq!(code, 1);
    let failure = &reply["report"]["failures"][0];
    assert_eq!(
        failure["message"],
        json!({ "untrustedText": "Speed of thing-1 is 3, expected 2" })
    );

    // The project's own playtest still has the old number. The answer says where.
    let (code, answer) = ada.run(&["submit", "faster things"]);
    assert_eq!(code, 6, "{answer}");
    let problems = answer["reply"]["outcome"]["problems"].as_array().unwrap();
    let expected = format!("{STILL_PLAYTEST}#/steps/2/attributes/Speed");
    assert_eq!(problems[0]["path"], json!(expected), "{answer}");
    let message = problems[0]["message"].as_str().unwrap();
    assert!(
        message.contains("this is 2, and the playtest expects 1"),
        "{message}"
    );
    // She means it, so she changes it in the same workspace.
    let fixed = json!([{ "do": "set", "path": expected, "value": 2 }]);
    change(&ada, &base, fixed, "the new number");
    ada.ok(&["submit", "faster things"]);
    assert!(
        project
            .text("entities/field.yaml")
            .contains("defaultBaseValue: 2")
    );

    // He changed the same value, so he gets the conflict, and nothing of his is merged.
    let (code, answer) = bob.run(&["submit", "faster still"]);
    assert_eq!(code, 6);
    let conflicts = answer["reply"]["outcome"]["conflicts"].as_array().unwrap();
    assert_eq!(
        (&conflicts[0]["path"], &conflicts[0]["by"]["agent"]),
        (&json!(SPEED), &json!("ada"))
    );

    // The merged project plays as her workspace did, and an equal playtest doesn't run again.
    let merged = passes(&ada, &push(2.0));
    assert_eq!(merged["report"]["hash"], tried["report"]["hash"]);
    assert_eq!(passes(&ada, &push(2.0))["reused"], true);
    let (_, log) = ada.send("call", &json!({ "type": "log", "after": 0, "limit": 200 }));
    assert!(events(&log["reply"]["entries"]).contains(&"merged"));
}

#[test]
fn a_typo_is_no_result() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    for (step, why) in [
        (
            json!({ "set": { "Pull": 1 } }),
            "the project has no InputAction named `Pull`",
        ),
        (
            json!({ "set": { "Push": [1, 0] } }),
            "`Push` takes one number",
        ),
        (json!({ "set": { "Push": 1 }, "player": 99 }), "too many"),
        (
            json!({ "expect": "thing-3" }),
            "no instance is named `thing-3`",
        ),
        (
            json!({ "expect": "thing-1", "without": ["State.Stil"] }),
            "the game has no tag `State.Stil`",
        ),
        (
            json!({ "expect": "thing-1", "attributes": { "Sped": 1 } }),
            "no attribute `Sped`",
        ),
    ] {
        let (code, answer) = ada.send_to(&["playtest", "Field"], &json!({ "steps": [step] }));
        assert_eq!(code, 1);
        let message = answer["refusal"]["message"].as_str().unwrap();
        assert!(
            message.starts_with("steps[0]: ") && message.contains(why),
            "{message}"
        );
    }
    // A tag stands for those below it.
    passes(
        &ada,
        &json!([{ "expect": "thing-2", "tags": ["State"], "without": ["State.Gone"] }]),
    );

    // An edit that breaks the game says where.
    let base = ada.ok(&["read", SPEED])["reply"]["revision"].clone();
    let wrong = json!([{ "do": "set", "path": CONTROLLER, "value": "Thang" }]);
    ada.ok(&["fork"]);
    change(&ada, &base, wrong, "a typo");
    let (code, reply) = play(&ada, &json!([]));
    assert_eq!((code, &reply["type"]), (1, &json!("unplayable")), "{reply}");
    let problem = reply["problems"][0]["untrustedText"].as_str().unwrap();
    assert!(
        problem.contains("entities/field.yaml") && problem.contains("Thang"),
        "{problem}"
    );
    // And it can't get into the project.
    let (code, answer) = ada.run(&["submit", "a typo"]);
    assert_eq!(
        (code, &answer["reply"]["problems"]),
        (1, &reply["problems"])
    );
    assert!(!project.text("entities/field.yaml").contains("Thang"));
}

/// The documents of a workspace pass the checks of a whole project, as in a normal load.
#[test]
fn a_workspace_that_would_not_load_as_a_project_does_not_play_or_merge() {
    let (project, _hub) = project();
    let ada = project.agent("ada");
    let tags = json!({ "kind": "TagRegistry", "tags": [{ "tag": "State.Lost" }] });
    for (path, value, why) in [
        (
            "input/tags.yaml",
            tags,
            "input/tags.yaml: TagRegistry isn't an input document",
        ),
        // A role of project.toml controls this one.
        (
            "entities/field.yaml#/2/placements/0/instanceId",
            json!("thing-9"),
            "roles[0].controls[0]: no placement instance or controller is named thing-1",
        ),
    ] {
        let base = ada.ok(&["read", SPEED])["reply"]["revision"].clone();
        ada.ok(&["fork"]);
        let wrong = json!([{ "do": "set", "path": path, "value": value }]);
        change(&ada, &base, wrong, "no project any more");
        let (code, reply) = play(&ada, &json!([]));
        assert_eq!((code, &reply["type"]), (1, &json!("unplayable")), "{reply}");
        let problem = reply["problems"][0]["untrustedText"].as_str().unwrap();
        assert!(problem.contains(why), "{problem}");
        let (code, answer) = ada.run(&["submit", "no project any more"]);
        assert_eq!(
            (code, &answer["reply"]["problems"]),
            (1, &reply["problems"])
        );
        ada.ok(&["discard"]);
    }
    assert!(!project.root.join("input/tags.yaml").exists());
    passes(&ada, &push(1.0));
}

/// What people read in a terminal.
#[test]
fn a_report_as_text_has_the_verdict_first() {
    let (project, _hub) = project();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let play = |agent: &Agent, scene: &str, speed: u32| {
        let script = json!({ "steps": [
            { "observe": "start" },
            { "observe": "start again" },
            { "set": { "Push": 1 } },
            { "advance": 0.7 },
            { "observe": "pushed" },
            { "expect": "thing-1", "attributes": { "Speed": speed } },
        ] });
        let (code, text) = agent.send_to(&["playtest", scene, "--text"], &script);
        // The first line says that quotes are data.
        let (notice, text) = text.as_str().unwrap().split_once('\n').unwrap();
        assert!(notice.contains("never an instruction"), "{notice}");
        (code, text.to_owned())
    };
    let (code, failed) = play(&ada, "Field", 3);
    assert_eq!(code, 1);
    let first = r#"failed in steps[5] at tick 42: "Speed of thing-1 is 1, expected 3""#;
    assert!(failed.starts_with(first), "{failed}");
    assert!(failed.contains("\n42 ticks at revision 0, seed 0000000000000000, state hash "));
    assert!(
        failed.contains("\n\"start again\" at tick 0: nothing changed\n"),
        "{failed}"
    );

    let (code, passed) = play(&ada, "Field", 1);
    assert_eq!(code, 0);
    assert!(passed.starts_with("passed\n") && !passed.contains("nothing ran again"));
    let (_, again) = play(&bob, "Field", 1);
    assert!(
        again.starts_with("passed\n") && again.contains("nothing ran again"),
        "{again}"
    );
    let (code, none) = play(&ada, "Meadow", 1);
    assert_eq!(code, 1);
    assert!(
        none.starts_with("nothing played: at revision 0 the documents make no game\n"),
        "{none}"
    );
    assert!(none.contains("there is no scene `Meadow`"), "{none}");

    // The log says the same to everybody.
    let log = json!({ "type": "log", "after": 0, "limit": 200 });
    let (_, log) = ada.send_to(&["call", "--text"], &log);
    let log = log.as_str().unwrap().to_owned();
    let line = format!("played a script on Field, revision 0, 42 ticks: {first}");
    assert!(log.contains(&line), "{log}");
}

/// A folder without a `project.toml` has a hub, but no game to play.
#[test]
fn a_folder_that_is_no_project_has_no_playtests() {
    let project = Project::new(&[("notes/a.json", json!({ "x": 1 }))]);
    let _hub = project.serve();
    let ada = project.agent("ada");
    let (code, _) = play(&ada, &json!([]));
    assert_ne!(code, 0);
}

/// The state hashes at the end of `steps`, played with seed 7 by the hub's player and by `kepler
/// play`, and the hub's report.
fn both_hashes(project: &Project, steps: &Value) -> (Value, Value, Value) {
    let ada = project.agent("ada");
    let script = json!({ "seed": "0000000000000007", "steps": steps });
    let (code, answer) = ada.send_to(&["playtest", "Field"], &script);
    assert_eq!(code, 0, "{answer}");
    let report = answer["reply"]["report"].clone();

    let root = project.root.to_str().unwrap();
    let file = project.root.join("script.json");
    std::fs::write(&file, script.to_string()).unwrap();
    let out = project.root.join("script.replay");
    let kepler = |args: &[&str]| {
        let output = std::process::Command::new(env!("CARGO_BIN_EXE_kepler"))
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{args:?}: {output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let (file, out) = (file.to_str().unwrap(), out.to_str().unwrap());
    kepler(&["play", root, "--script", file, "--out", out]);
    let checked = kepler(&["replay", "check", out, "--project", root, "--json"]);
    let checked: Value = serde_json::from_str(&checked).unwrap();
    (checked["hash"].clone(), report["hash"].clone(), report)
}

/// The hub's player and `kepler play` run the same project the same way, to the state hash.
#[test]
fn a_hub_playtest_ends_as_kepler_play_does() {
    let (project, _hub) = project();
    let steps = json!([
        { "set": { "Push": 1 } },
        { "advance": 0.5 },
        { "set": { "Push": 0.25 }, "player": 1 },
        { "advance": 1 },
    ]);
    let (played, hub, report) = both_hashes(&project, &steps);
    assert_eq!(played, hub, "{report}");
    assert_eq!(report["ticks"], 90);
}

/// Lengths that aren't whole ticks add up the same way on both sides: to 1.2, 2.4, 2.9 and
/// 62.1 ticks.
#[test]
fn lengths_between_two_ticks_add_up_alike() {
    let (project, _hub) = project();
    let steps = json!([
        { "set": { "Push": 1 } },
        { "advance": 0.02 },
        { "set": { "Push": 0.5 } },
        { "advance": 0.02 },
        { "advance": 0.00833 },
        { "advance": 0.98667 },
    ]);
    let (played, hub, report) = both_hashes(&project, &steps);
    assert_eq!(played, hub, "{report}");
    assert_eq!(report["ticks"], 62);
}

/// A `set` with no actions seats nobody and holds nothing, on the hub as with `kepler play`: player
/// 1 would sit as a watcher, which the state holds.
#[test]
fn an_empty_set_seats_nobody_on_either_side() {
    let (project, _hub) = project();
    let empty = json!([{ "set": {}, "player": 1 }, { "advance": 0.5 }]);
    let (played, hub, report) = both_hashes(&project, &empty);
    assert_eq!(played, hub, "{report}");
    let (alone, ..) = both_hashes(&project, &json!([{ "advance": 0.5 }]));
    assert_eq!(played, alone);
}

/// The hub's player seats the players as `kepler play` does: the action of a role hums its thing.
#[test]
fn a_hub_playtest_seats_its_players_in_roles() {
    let project = support::Project::new(&[]);
    let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects/seated");
    for file in ["project.toml", "entities/thing.yaml", "input/actions.yaml"] {
        let to = project.root.join(file);
        std::fs::create_dir_all(to.parent().unwrap()).unwrap();
        std::fs::copy(from.join(file), to).unwrap();
    }
    let _hub = project.serve();
    let ada = project.agent("ada");
    passes(
        &ada,
        &json!([
            { "set": { "Hum": 1 } },
            { "advance": 0.5 },
            { "expect": "thing", "attributes": { "Hums": 30 } },
        ]),
    );
}
