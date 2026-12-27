//! Logs of older hubs still open, and say the same.
//!
//! `logs/m1.jsonl` comes from the hub at the end of M1, protocol version 3. Two agents used it with
//! the `kepler hub` commands: edits with a conflict, a workspace, a message, a task, a decision, a
//! playtest that found no game, a document that was removed, and a change by hand. Bob never left.

mod support;

use kepler_hub::Hub;
use kepler_protocol::hub::{Entry, Event, Reply, Request};
use serde_json::{Value, json};
use support::{Agent, LOG, Project};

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
