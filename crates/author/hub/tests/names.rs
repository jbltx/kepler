//! A path can name an array element by its `name`, such as a step of a playtest.

mod support;

use kepler_hub::Hub;
use kepler_protocol::{
    Revision, WorkspaceId,
    hub::{Code, Event, Reply, Request},
};
use serde_json::json;
use support::{Agent, Project, edit, insert, path, remove, set};

const LAVA: &str = "playtests/lava.json";

fn lava() -> Project {
    let steps = json!({ "steps": [
        { "set": { "Key.S": 1 } },
        { "name": "walk", "advance": 1.6 },
        { "name": "burnt", "expect": "player-1", "attributes": { "Health": 95 } },
    ] });
    Project::new(&[(LAVA, &steps.to_string())])
}

fn at(pointer: &str) -> String {
    format!("{LAVA}#{pointer}")
}

#[test]
fn an_edit_and_a_read_can_use_a_name() {
    let project = lava();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, value) = ada.read(hub, &at("/steps/burnt/attributes/Health"));
    assert_eq!(value, Some(json!(95)));

    // `insert` needs an index at its end, so a name only comes before it.
    let longer = vec![
        set(&at("/steps/walk/advance"), json!(2.0)),
        set(&at("/steps/burnt/attributes/Health"), json!(90)),
        set(&at("/steps/burnt/tags"), json!(["Burning"])),
        insert(&at("/steps/burnt/tags/0"), json!("Hot")),
    ];
    let now = ada.applied(hub, edit(base, &[&at("/steps/walk")], longer, "longer"));
    let steps = &project.json(LAVA).unwrap()["steps"];
    assert_eq!(steps[1]["advance"], json!(2.0));
    assert_eq!(steps[2]["attributes"]["Health"], json!(90));
    assert_eq!(steps[2]["tags"], json!(["Hot", "Burning"]));
    // The log only has indices.
    let merged = ada
        .at(hub, &at("/steps/2/attributes/Health"), now.0)
        .unwrap();
    assert_eq!(merged, Some(json!(90)));
    let mut rev = Agent::join(hub, "rev");
    let log = rev.call(
        hub,
        Request::Log {
            after: kepler_protocol::Sequence(0),
            limit: 100.try_into().unwrap(),
        },
    );
    let Ok(Reply::Entries { entries, .. }) = log else {
        panic!("{log:?}");
    };
    let paths: Vec<String> = entries
        .iter()
        .filter_map(|entry| match &entry.event {
            Event::Merged { paths, .. } => Some(paths.iter().map(|p| p.untrusted_path.to_string())),
            _ => None,
        })
        .flatten()
        .collect();
    assert!(
        paths.contains(&at("/steps/2/attributes/Health")),
        "{paths:?}"
    );
    assert!(paths.iter().all(|p| !p.contains("burnt")), "{paths:?}");

    // A step that somebody moves keeps its name.
    let first = vec![insert(&at("/steps/0"), json!({ "advance": 0.5 }))];
    let now = ada.applied(hub, edit(now, &[], first, "wait first"));
    let gone = vec![remove(&at("/steps/walk"))];
    ada.applied(hub, edit(now, &[], gone, "no walk"));
    let steps = &project.json(LAVA).unwrap()["steps"];
    assert_eq!(steps.as_array().unwrap().len(), 3);
    assert_eq!(steps[2]["name"], json!("burnt"));
}

#[test]
fn a_name_that_nobody_has_is_refused() {
    let project = lava();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let wrong = edit(
        Revision(0),
        &[],
        vec![set(&at("/steps/run/advance"), json!(1))],
        "x",
    );
    let refusal = ada.call(hub, wrong).unwrap_err();
    assert_eq!(refusal.code, Code::BadRequest);
    assert_eq!(
        refusal.message,
        format!("no element of {LAVA}#/steps is named \"run\"")
    );
    let read = Request::Read {
        paths: vec![path(&at("/steps/run"))].try_into().unwrap(),
        workspace: None,
    };
    assert_eq!(ada.code(hub, read), Code::BadRequest);
    assert!(project.text(LAVA).unwrap().contains("\"walk\""));
}

/// By its name and by its index, two agents still mean the same step.
#[test]
fn a_name_and_an_index_conflict() {
    let project = lava();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let zero = Revision(0);
    let by_index = vec![set(&at("/steps/1/advance"), json!(3.0))];
    ada.applied(hub, edit(zero, &[], by_index, "x"));
    let by_name = vec![set(&at("/steps/walk/advance"), json!(1.0))];
    let (_, conflicts) = bob.conflicts(hub, edit(zero, &[], by_name, "y"));
    assert_eq!(conflicts[0].path, path(&at("/steps/1/advance")));

    // The name is found as the author saw it: at its base, or in its workspace.
    let mine = fork(hub, &mut bob);
    let added = vec![set(&at("/steps/1/name"), json!("stroll"))];
    let mut request = edit(Revision(1), &[], added, "rename");
    within(&mine, &mut request);
    bob.applied(hub, request);
    let mut request = edit(
        Revision(1),
        &[],
        vec![set(&at("/steps/stroll/advance"), json!(4.0))],
        "z",
    );
    within(&mine, &mut request);
    bob.applied(hub, request);
    assert!(project.text(LAVA).unwrap().contains("\"walk\""));
}

fn fork(hub: &mut Hub, agent: &mut Agent) -> WorkspaceId {
    match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    }
}

fn within(name: &WorkspaceId, request: &mut Request) {
    if let Request::Edit { workspace, .. } = request {
        *workspace = Some(name.clone());
    }
}

/// Changes apply in order, so a name means the element that has it after the earlier ones.
#[test]
fn a_name_follows_its_element_through_earlier_changes() {
    let project = lava();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let changes = vec![
        insert(&at("/steps/0"), json!({ "advance": 0.5 })),
        set(&at("/steps/burnt/attributes/Health"), json!(80)),
        remove(&at("/steps/0")),
        set(&at("/steps/walk/advance"), json!(3.0)),
    ];
    ada.applied(hub, edit(Revision(0), &[], changes, "around"));
    let steps = &project.json(LAVA).unwrap()["steps"];
    assert_eq!(steps.as_array().unwrap().len(), 3);
    assert_eq!(steps[1]["advance"], json!(3.0));
    assert_eq!(steps[2]["attributes"]["Health"], json!(80));
    assert_eq!(steps[0], json!({ "set": { "Key.S": 1 } }));
}

/// A link names the element that had the name at its revision.
#[test]
fn a_link_can_use_a_name() {
    let project = lava();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let first = vec![insert(
        &at("/steps/0"),
        json!({ "name": "wait", "advance": 0.5 }),
    )];
    let now = ada.applied(hub, edit(Revision(0), &[], first, "wait first"));
    let old = ada
        .at(hub, &at("/steps/burnt/attributes/Health"), 0)
        .unwrap();
    assert_eq!(old, Some(json!(95)));
    assert_eq!(
        ada.at(hub, &at("/steps/wait/advance"), now.0).unwrap(),
        Some(json!(0.5))
    );
    let gone = ada.at(hub, &at("/steps/wait"), 0).unwrap_err();
    assert_eq!(gone.code, Code::BadRequest);
}
