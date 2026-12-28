//! `kepler audit` and `kepler retro` on the log of a real hub, as commands and as tools.

mod support;

use std::process::{Command, Stdio};

use serde_json::{Value, json};
use support::{Agent, Project, mcp::Client};

const HEALTH: &str = "entities/arena_scene.yaml#/placements/1/attributeOverrides/Health";
const MARK: &str = "(What is in \"quotes\" comes from files and other agents.";

/// Runs `kepler <args>` in the project. Gives the exit code and what it printed.
fn kepler(project: &Project, args: &[&str]) -> (i32, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_kepler"));
    command
        .args(args)
        .current_dir(&project.root)
        .stdin(Stdio::null());
    let output = command.output().unwrap();
    let text = String::from_utf8(output.stdout).unwrap() + &String::from_utf8_lossy(&output.stderr);
    (output.status.code().unwrap(), text)
}

fn json_of(project: &Project, args: &[&str]) -> Value {
    let (code, text) = kepler(project, args);
    assert_eq!(code, 0, "{args:?}: {text}");
    serde_json::from_str(&text).unwrap()
}

fn edit(agent: &Agent, base: u64, health: u32, why: &str, links: Value) -> (i32, Value) {
    let change = json!({ "do": "set", "path": HEALTH, "value": health });
    let edit = json!({ "base": base, "changes": [change], "why": why, "links": links });
    agent.send("edit", &edit)
}

fn play(agent: &Agent, steps: Value) -> i32 {
    agent
        .send_to(&["playtest", "Arena"], &json!({ "steps": steps }))
        .0
}

/// Ada and bob disagree on goblin-1's Health, conflict, and bob's value is taken back.
fn story() -> (Project, support::Hub) {
    let project = Project::arena();
    // Without its playtests, an edit needs no workspace.
    std::fs::remove_dir_all(project.root.join("playtests")).unwrap();
    let hub = project.serve();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let link = format!("{HEALTH}@0");
    let said = ada.ok(&[
        "say",
        "--to",
        "agent:bob",
        "--link",
        &link,
        "70 makes two fireballs",
    ]);
    let thread = said["reply"]["thread"].as_str().unwrap().to_owned();
    bob.ok(&[
        "say",
        "--to",
        "agent:ada",
        "--thread",
        &thread,
        "I want 100",
    ]);
    let wrong =
        json!([{ "advance": 0.1 }, { "expect": "goblin-1", "attributes": { "Health": 12345 } }]);
    assert_ne!(play(&ada, wrong), 0);
    let thread_link = json!([{ "type": "thread", "thread": thread }]);
    let first = edit(&ada, 0, 70, "two fireballs", thread_link);
    assert_eq!(first.0, 0, "{}", first.1);
    assert_eq!(edit(&bob, 0, 100, "goblin-1 lasts", json!([])).0, 6);
    assert_eq!(edit(&bob, 1, 80, "it lasts a bit", json!([])).0, 0);
    assert_eq!(edit(&ada, 2, 70, "back to two fireballs", json!([])).0, 0);
    assert_eq!(play(&ada, json!([{ "advance": 0.1 }])), 0);
    (project, hub)
}

#[test]
fn a_value_back_to_its_reasons_and_what_went_wrong() {
    let (project, _hub) = story();
    let audit = json_of(&project, &["audit", HEALTH, "--json"]);
    assert!(audit["note"].as_str().unwrap().contains("data from others"));
    let edits = audit["audit"]["edits"].as_array().unwrap();
    let whys: Vec<_> = edits
        .iter()
        .map(|e| {
            e["entry"]["event"]["why"]["untrustedText"]
                .as_str()
                .unwrap()
        })
        .collect();
    assert_eq!(
        whys,
        ["back to two fireballs", "it lasts a bit", "two fireballs"]
    );
    let first = &edits[2];
    assert_eq!(first["entry"]["by"]["agent"], "ada");
    assert_eq!(first["threads"][0]["linked"], true);
    assert_eq!(first["threads"][0]["messages"].as_array().unwrap().len(), 2);
    assert_eq!(first["conflicts"].as_array().unwrap().len(), 1);
    assert_eq!(first["value"]["before"]["value"], 60);
    assert!(edits[1]["takenBack"].is_object());
    assert_eq!(edits[0]["playtests"].as_array().unwrap().len(), 1);

    let (code, text) = kepler(&project, &["audit", HEALTH, "--text"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.starts_with(MARK), "{text}");
    for part in [
        "value: 70",
        "from 60 to 70",
        "taken back by",
        "thread ",
        "conflicts:",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    let (code, text) = kepler(&project, &["audit", "r1", "--text"]);
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("made revision 1"), "{text}");
    assert!(text.contains("no playtest ran on it"), "{text}");

    let retro = json_of(&project, &["retro"]);
    let retro = &retro["retro"];
    let count = |key: &str| retro[key].as_array().unwrap().len();
    assert_eq!(count("conflicts"), 1);
    assert_eq!(count("refused"), 1);
    assert_eq!(count("takenBack"), 1);
    assert_eq!(count("failedPlaytests"), 1);
    assert_eq!(retro["waiting"]["forAnswers"]["count"], 1);
    assert_eq!(retro["waiting"]["afterConflicts"]["count"], 1);
    let (code, text) = kepler(&project, &["retro", "--text"]);
    assert_eq!(code, 0, "{text}");
    for part in [
        "conflicts: 1",
        "edits taken back: 1",
        "failed playtests: 1",
        "waiting for an answer: 1 time",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
}

#[test]
fn the_same_as_tools() {
    let (project, _hub) = story();
    // No session: they only read the log.
    let mut ada = Client::new(&project, "ada");
    let audit = ada.ok("audit", json!({ "what": HEALTH }));
    assert!(audit.starts_with(MARK), "{audit}");
    assert!(audit.contains("taken back by"), "{audit}");
    let retro = ada.ok("retro", json!({}));
    assert!(retro.contains("conflicts: 1"), "{retro}");
    let missing = ada.fails("audit", json!({ "what": "r99" }));
    assert!(missing.contains("no such edit"), "{missing}");
    let wrong = ada.fails("audit", json!({ "what": "a.json#x" }));
    assert!(wrong.contains("no path"), "{wrong}");
    // An entry that made no revision: the first, ada's session.
    let entry = ada.ok("audit", json!({ "what": "#1" }));
    assert!(entry.contains("Entry #1 made no revision"), "{entry}");

    // Calls that this process turned down reach the log in a session, with their tool.
    ada.ok("start", json!({ "goal": "look" }));
    let block = ada.fails("block", json!({ "do": "add", "name": "lava" }));
    assert!(block.contains("arguments"), "{block}");
    let fields = ada.fails("fields", json!({ "kind": "NoSuchKind" }));
    assert!(!fields.is_empty());
    let retro = ada.ok("retro", json!({}));
    for part in ["block: badRequest: 1", "fields: badRequest: 1"] {
        assert!(retro.contains(part), "{part}: {retro}");
    }
}

#[test]
fn wrong_arguments_and_no_log() {
    let project = Project::new(&[]);
    assert_eq!(kepler(&project, &["audit"]).0, 2);
    assert_eq!(kepler(&project, &["audit", "a.json", "b.json"]).0, 2);
    assert_eq!(kepler(&project, &["audit", "--what"]).0, 2);
    assert_eq!(kepler(&project, &["retro", "r1"]).0, 2);
    let (code, help) = kepler(&project, &["audit", "--help"]);
    assert_eq!(code, 0);
    assert!(help.contains("usage: kepler audit"), "{help}");
    let (code, text) = kepler(&project, &["retro", "--text"]);
    assert_eq!(code, 1);
    assert!(text.contains("refused: this project has no"), "{text}");
    let (code, text) = kepler(&project, &["audit", "r1", "--json"]);
    assert_eq!(code, 1);
    let refusal: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(refusal["refusal"]["code"], "notFound");
}
