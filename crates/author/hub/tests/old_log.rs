//! Logs of older hubs still open, and say the same.
//!
//! `logs/m1.jsonl` comes from the hub at the end of M1, protocol version 3. Two agents used it with
//! the `kepler hub` commands: edits with a conflict, a workspace, a message, a task, a decision, a
//! playtest that found no game, a document that was removed, and a change by hand. Bob never left.

mod support;

use kepler_hub::Hub;
use kepler_protocol::{
    Revision,
    hub::{Entry, Event, Reply, Request},
};
use serde_json::{Value, json};
use support::{Agent, LOG, Project, edit, set};

const M1: &str = include_str!("logs/m1.jsonl");

/// The project as that hub left it: its log, and the last text of each file in it.
fn project() -> Project {
    let project = Project::new(&[]);
    project.write(LOG, M1);
    for line in M1.lines() {
        let line: Value = serde_json::from_str(line).unwrap();
        for file in line["files"].as_array().into_iter().flatten() {
            let doc = file["doc"].as_str().unwrap();
            match file["text"].as_str() {
                Some(text) => project.write(doc, text),
                None => std::fs::remove_file(project.root.join(doc)).unwrap(),
            }
        }
    }
    project
}

fn log(agent: &mut Agent, hub: &mut Hub) -> Vec<Entry> {
    let request: Request =
        serde_json::from_value(json!({ "type": "log", "after": 0, "limit": 200 })).unwrap();
    match agent.call(hub, request) {
        Ok(Reply::Entries { entries, .. }) => entries,
        other => panic!("{other:?}"),
    }
}

/// Only the line of such a merge had its workspace, and not its entry.
#[test]
fn an_old_merge_names_its_workspace() {
    let project = project();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let merges: Vec<_> = log(&mut ada, hub)
        .into_iter()
        .filter_map(|entry| match entry.event {
            Event::Merged {
                workspace, links, ..
            } => Some((workspace.map(|w| w.0), links)),
            _ => None,
        })
        .collect();
    let from = Some("61957e86afb11ea60b8bb6a0aa67679c".to_owned());
    assert_eq!(merges, [(None, vec![]), (from, vec![]), (None, vec![])]);
}

/// Each line of that log has whole documents. Patches go on top of them.
#[test]
fn an_old_log_goes_on() {
    let project = project();
    let burn = "effects/burn.json";
    // The versions that the log has, by hand: the hub has to give the same ones.
    let mut known: Vec<(u64, Value)> = vec![];
    let mut revision = 0;
    for line in M1.lines().skip(1) {
        let line: Value = serde_json::from_str(line).unwrap();
        for entry in line["entries"].as_array().into_iter().flatten() {
            revision = entry["event"]["revision"].as_u64().unwrap_or(revision);
        }
        for file in line["files"].as_array().into_iter().flatten() {
            if file["doc"] == burn {
                let text = file["text"].as_str().unwrap();
                known.push((revision, serde_json::from_str(text).unwrap()));
            }
        }
    }
    assert!(known.len() > 2, "{known:?}");

    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    let Revision(now) = ada.brief(&mut hub).revision;
    let mut document = project.json(burn).unwrap();
    for i in 1..=5 {
        document["added"] = json!(i);
        let changes = vec![set("effects/burn.json#/added", json!(i))];
        ada.applied(
            &mut hub,
            edit(Revision(now + i - 1), &[], changes, "goes on"),
        );
        known.push((now + i, document.clone()));
    }
    let text = project.text(LOG).unwrap();
    assert!(text.starts_with(M1) && text.contains(r#""text":[{"at":"#));
    // Both hubs: the one that wrote them, and one that finds them in the log.
    for _ in 0..2 {
        for (revision, document) in &known {
            let found = ada.at(&mut hub, burn, *revision).unwrap();
            assert_eq!(found.as_ref(), Some(document), "at {revision}");
        }
        drop(hub);
        hub = project.open();
        ada = Agent::join(&mut hub, "ada");
    }
}
