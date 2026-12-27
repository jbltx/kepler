//! Two agents, each in its own workspace, with the real programs and a real hub.

mod support;

use serde_json::{Value, json};
use support::{Agent, Hub, Project, events};

const BURN: &str = "effects/burn.json";
const ICE: &str = "effects/ice.json";

fn edit(base: &Value, reads: &[&str], sets: &[(&str, Value)], why: &str) -> Value {
    let set = |(path, value): &(&str, Value)| json!({ "do": "set", "path": path, "value": value });
    let changes: Vec<_> = sets.iter().map(set).collect();
    json!({ "base": base, "reads": reads, "changes": changes, "why": why })
}

fn applied((code, answer): (i32, Value)) -> Value {
    let outcome = &answer["reply"]["outcome"];
    assert_eq!(
        (code, &outcome["result"]),
        (0, &json!("applied")),
        "{answer}"
    );
    outcome["revision"].clone()
}

fn value(answer: &Value) -> &Value {
    &answer["reply"]["values"][0]["value"]
}

/// Ada makes the fire faster, and Bob makes it stronger and adds ice. `between` runs after each
/// step, and may start the hub again.
fn conflict_and_merge(project: &Project, mut between: impl FnMut(&[&Agent])) {
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    let mut next = || between(&[&ada, &bob]);
    for agent in [&ada, &bob] {
        agent.ok(&["fork"]);
    }
    next();
    let base = ada.ok(&["read", BURN])["reply"]["revision"].clone();
    let faster = edit(
        &base,
        &[],
        &[("effects/burn.json#/period", json!(0.5))],
        "fast",
    );
    applied(ada.send("edit", &faster));
    let period = "effects/burn.json#/period";
    let stronger = |base, damage| {
        let sets = [("effects/burn.json#/damage", json!(damage))];
        edit(base, &[period], &sets, "strong")
    };
    applied(bob.send("edit", &stronger(&base, 10)));
    applied(bob.send(
        "edit",
        &edit(&base, &[], &[(ICE, json!({ "slow": 2 }))], "ice"),
    ));
    next();

    // Nobody sees the other's edits, and the files are as before.
    let seen = ada.ok(&["read", BURN]);
    assert!(seen["workspace"].is_string(), "{seen}");
    assert_eq!(value(&seen), &json!({ "period": 0.5, "damage": 5 }));
    assert_eq!(
        value(&bob.ok(&["read", BURN])),
        &json!({ "period": 1.0, "damage": 10 })
    );
    assert_eq!(project.json(BURN), json!({ "period": 1.0, "damage": 5 }));
    next();

    let first = applied(ada.run(&["submit", "fire feels slow"]));
    assert_eq!(project.json(BURN), json!({ "period": 0.5, "damage": 5 }));
    next();

    // Bob gets a conflict, and nothing of his is merged.
    let (code, answer) = bob.run(&["submit", "a hot fire, and ice"]);
    let outcome = &answer["reply"]["outcome"];
    assert_eq!(
        (code, &outcome["result"]),
        (6, &json!("conflict")),
        "{answer}"
    );
    let conflicts = outcome["conflicts"].as_array().unwrap();
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0]["path"], period);
    assert_eq!(conflicts[0]["now"], 0.5);
    // The reason comes from another agent, so it is marked.
    let why = json!({ "untrustedText": "fire feels slow" });
    assert_eq!(conflicts[0]["by"]["why"], why);
    assert!(!project.root.join(ICE).exists());
    let old = bob.ok(&["read", BURN]);
    let hint = old["hint"].as_str().unwrap();
    assert!(hint.contains("your workspace stays at revision"), "{old}");
    assert!(seen.get("hint").is_none(), "{seen}");
    next();

    // He settles it, and both are in.
    applied(bob.send("edit", &stronger(&first, 6)));
    next();
    let second = applied(bob.run(&["submit", "a hot fire, and ice"]));
    assert!(second.as_u64() > first.as_u64());
    assert_eq!(project.json(BURN), json!({ "period": 0.5, "damage": 6 }));
    assert_eq!(project.json(ICE), json!({ "slow": 2 }));
    next();
    // Both are back in the project itself.
    for agent in [&ada, &bob] {
        let seen = agent.ok(&["read", BURN]);
        assert_eq!(value(&seen), &json!({ "period": 0.5, "damage": 6 }));
        assert!(seen.get("workspace").is_none(), "{seen}");
        assert_eq!(agent.run(&["submit", "again"]).0, 1);
    }
}

fn game() -> Project {
    Project::new(&[(BURN, json!({ "period": 1.0, "damage": 5 }))])
}

#[test]
fn two_agents_in_workspaces_conflict_and_both_merge() {
    let project = game();
    let _hub = project.serve();
    conflict_and_merge(&project, |_| {});
}

/// The hub crashes after each step. The agents open new sessions and go on where they were.
#[test]
fn workspaces_survive_a_hub_that_crashes_after_each_step() {
    let project = game();
    let mut hub: Option<Hub> = Some(project.serve());
    conflict_and_merge(&project, |agents| {
        drop(hub.take());
        hub = Some(project.serve());
        for agent in agents {
            assert_eq!(agent.run(&["brief"]).0, 4, "its session ended with the hub");
            agent.ok(&["open", "--role", "author", "go on"]);
        }
    });
}

#[test]
fn a_workspace_can_be_thrown_away() {
    let project = game();
    let hub = project.serve();
    let ada = project.agent("ada");
    for command in [&["submit", "x"][..], &["discard"]] {
        let (code, why) = ada.run(command);
        assert_eq!(code, 1);
        assert!(why.as_str().unwrap().contains("no workspace"), "{why}");
    }
    ada.ok(&["fork"]);
    let (code, why) = ada.run(&["fork"]);
    assert_eq!(code, 1);
    assert!(why.as_str().unwrap().contains("already"), "{why}");
    let base = json!(0);
    applied(ada.send("edit", &edit(&base, &[], &[(BURN, json!(1))], "try")));
    let shown = ada.command(&["brief", "--text"]).output().unwrap();
    let shown = String::from_utf8(shown.stdout).unwrap();
    assert!(shown.contains("you are in a workspace"), "{shown}");
    ada.ok(&["discard"]);
    let old = json!({ "period": 1.0, "damage": 5 });
    assert_eq!(value(&ada.ok(&["read", BURN])), &old);

    // It went away with the log. The next command says so, and the one after it goes on.
    ada.ok(&["fork"]);
    drop(hub);
    let log = project.root.join(".kepler/local/log.jsonl");
    let text = std::fs::read_to_string(&log).unwrap();
    let last = text.trim_end().rfind('\n').unwrap();
    std::fs::write(&log, &text[..=last]).unwrap();
    let _hub = project.serve();
    ada.ok(&["open", "--role", "author", "go on"]);
    let edit = edit(&base, &[], &[(BURN, json!(1))], "try");
    let (code, refused) = ada.send("edit", &edit);
    let message = refused["refusal"]["message"].as_str().unwrap();
    assert!(
        code == 1 && message.contains("project itself again"),
        "{message}"
    );
    assert_eq!(project.json(BURN), old);
    assert_eq!(value(&ada.ok(&["read", BURN])), &old);
}

/// A look into a workspace asks the hub twice, and the first answer can have the news.
#[test]
fn a_look_into_a_workspace_brings_the_news() {
    let project = game();
    let _hub = project.serve();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));
    bob.ok(&["fork"]);
    bob.ok(&["read", BURN]);
    applied(ada.send("edit", &edit(&json!(0), &[], &[(BURN, json!(1))], "try")));
    let seen = bob.ok(&["read", BURN]);
    assert_eq!(events(&seen["inbox"]), ["merged"]);
    assert_eq!(value(&seen), &json!(1));
}

/// Nobody can be asked about it, so the agent hears just that, and goes on from the new value.
#[test]
fn a_change_without_the_hub_has_no_author() {
    let project = game();
    let _hub = project.serve();
    let ada = project.agent("ada");
    let base = ada.ok(&["read", BURN])["reply"]["revision"].clone();
    project.write(BURN, &json!({ "period": 3, "damage": 5 }));
    let slower = |base| {
        edit(
            base,
            &[],
            &[("effects/burn.json#/period", json!(2))],
            "slow",
        )
    };
    let (code, answer) = ada.send("edit", &slower(&base));
    assert_eq!(code, 6);
    let outcome = &answer["reply"]["outcome"];
    assert_eq!(outcome["conflicts"][0]["by"], json!({ "type": "outside" }));
    let news = ada.run(&["wait", "--seconds", "0"]).1;
    assert_eq!(events(&news["reply"]["entries"]), ["changedOutside"]);
    applied(ada.send("edit", &slower(&outcome["revision"])));
    assert_eq!(project.json(BURN), json!({ "period": 2, "damage": 5 }));
}
