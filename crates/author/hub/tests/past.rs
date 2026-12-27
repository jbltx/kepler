//! Reading the log beside a hub, and without one.

mod support;

use kepler_hub::{Known, Past, WorkspaceChange, WorkspaceStep};
use kepler_protocol::{
    ContentHash, Revision, Sequence, WorkspaceId,
    hub::{Code, Entry, Event, Link, Reply, Request, Untrusted},
};
use serde_json::json;
use support::{Agent, LOG, Project, edit, path, remove, set, text};

const BURN: &str = "effects/burn.json";

fn past(project: &Project) -> Past {
    Past::open(&project.root).unwrap()
}

/// Every file of the hub, with what is in it.
fn private(project: &Project) -> Vec<(String, Option<String>)> {
    let names = project.files(".kepler").into_iter();
    let mut files: Vec<_> = names
        .chain(project.files(".kepler/local"))
        .map(|name| (name.clone(), project.text(&name)))
        .collect();
    files.sort();
    files
}

#[test]
fn a_value_is_what_the_log_knew() {
    // Large enough to be logged as patches.
    let burn = json!({ "text": "x".repeat(2000), "damage": 5 }).to_string();
    let project = Project::new(&[(BURN, &burn)]);
    // The hub runs all the time.
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mut change = |base, change| {
        ada.applied(hub, edit(Revision(base), &[], vec![change], "tuning"));
    };
    change(0, set("effects/ice.json", json!({ "slow": 1 })));
    change(1, set("effects/burn.json#/damage", json!(6)));
    change(2, set("effects/burn.json#/damage", json!(7)));
    let early = past(&project);
    change(3, remove("effects/ice.json"));
    // The hub doesn't know this yet, so neither does the log.
    project.write(BURN, "{}");

    let past = past(&project);
    let value = |at: &str, revision| past.value(&path(at), Revision(revision)).unwrap();
    let damage = "effects/burn.json#/damage";
    assert_eq!(value(damage, 0), Known::Unseen);
    assert_eq!(value(damage, 1), Known::Value(json!(5)));
    assert_eq!(value(damage, 2), Known::Value(json!(6)));
    assert_eq!(value(damage, 3), Known::Value(json!(7)));
    assert_eq!(value(damage, 4), Known::Value(json!(7)));
    assert_eq!(value("effects/burn.json#/period", 4), Known::NoValue);
    assert_eq!(value("effects/ice.json#/slow", 3), Known::Value(json!(1)));
    assert_eq!(value("effects/ice.json#/slow", 4), Known::NoDocument);
    assert_eq!(value("effects/none.json", 4), Known::Unseen);

    // One that was open before still answers, for as far as the log went.
    let late = early.value(&path(damage), Revision(4)).unwrap_err();
    assert_eq!(late.code, Code::BadRequest);
    let still = early.value(&path(damage), Revision(2)).unwrap();
    assert_eq!(still, Known::Value(json!(6)));
}

#[test]
fn it_reads_beside_a_hub_and_changes_nothing() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#)]);
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    ada.read(&mut hub, BURN);
    let all = Request::Log {
        after: Sequence(0),
        limit: 200.try_into().unwrap(),
    };
    let Ok(Reply::Entries { entries, .. }) = ada.call(&mut hub, all) else {
        panic!("no log")
    };
    let mut before = private(&project);
    let read: Vec<Entry> = past(&project).entries().cloned().collect();
    assert_eq!(read, entries);
    assert_eq!(private(&project), before);

    // The hub is in the middle of a line.
    let log = project.text(LOG).unwrap();
    project.write(LOG, &(log.clone() + r#"{"entries":[{"sequ"#));
    before = private(&project);
    assert_eq!(past(&project).entries().count(), entries.len());
    drop(hub);
    // No hub runs.
    assert_eq!(past(&project).entries().count(), entries.len());
    assert_eq!(private(&project), before);

    project.write(LOG, &(log + "{}}\n"));
    let refusal = Past::open(&project.root).err().unwrap();
    assert_eq!(refusal.code, Code::Internal);
    assert!(refusal.message.contains("damaged"), "{}", refusal.message);
}

#[test]
fn a_project_without_a_log() {
    let project = Project::new(&[(BURN, "{}")]);
    let code = || Past::open(&project.root).err().unwrap().code;
    assert_eq!(code(), Code::NotFound);
    assert!(project.files(".kepler").is_empty());
    // A hub starts for the first time, and is still writing the first line.
    project.write(LOG, r#"{"kepler"#);
    assert_eq!(code(), Code::NotFound);
    let nowhere = Past::open(project.root.join("nowhere")).err().unwrap();
    assert_eq!(nowhere.code, Code::Internal);
}

#[test]
fn what_happened_in_workspaces() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5, "list": [1] }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let fork = |hub: &mut _, agent: &mut Agent| match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    };
    project.clock.pass(1);
    let mine = fork(hub, &mut ada);
    let theirs = fork(hub, &mut bob);
    let link = Link::Value {
        path: path("effects/burn.json#/damage"),
        revision: Revision(0),
    };
    project.clock.pass(1);
    let changes = json!([
        { "do": "set", "path": "effects/burn.json#/damage", "value": 6 },
        { "do": "insert", "path": "effects/burn.json#/list/-", "value": 2 },
    ]);
    let change = json!({ "type": "edit", "workspace": mine, "edit": {
        "base": 0, "changes": changes, "why": "hotter", "links": [link],
    } });
    ada.applied(hub, serde_json::from_value(change).unwrap());
    project.clock.pass(1);
    ada.applied(
        hub,
        Request::Submit {
            workspace: mine.clone(),
            why: text("a hot fire"),
            links: vec![],
        },
    );
    let discard = Request::Discard {
        workspace: theirs.clone(),
    };
    bob.call(hub, discard).unwrap();

    let past = past(&project);
    let step = |workspace: &WorkspaceId, after, time, what| WorkspaceStep {
        workspace: workspace.clone(),
        after: Sequence(after),
        time,
        what,
    };
    let forked = |name| WorkspaceChange::Forked {
        agent: support::agent(name),
        base: Revision(0),
    };
    let edited = WorkspaceChange::Edited {
        base: Revision(0),
        paths: ["effects/burn.json#/damage", "effects/burn.json#/list"]
            .map(|at| path(at).into())
            .into(),
        why: Untrusted {
            untrusted_text: "hotter".into(),
        },
        links: vec![link],
    };
    let merged = WorkspaceChange::Merged {
        revision: Revision(1),
    };
    // Both sessions opened first, and the merge is the third entry.
    assert_eq!(
        past.workspace_steps(),
        [
            step(&mine, 2, Some(1000), forked("ada")),
            step(&theirs, 2, Some(1000), forked("bob")),
            step(&mine, 2, Some(2000), edited),
            step(&mine, 2, Some(3000), merged),
            step(&theirs, 3, None, WorkspaceChange::Discarded),
        ]
    );
    let third = past.entries().nth(2).unwrap();
    assert!(matches!(third.event, Event::Merged { .. }), "{third:?}");
}

/// The log of an older hub, from the end of M1.
#[test]
fn it_reads_an_old_log() {
    let project = Project::new(&[]);
    project.write(LOG, include_str!("logs/m1.jsonl"));
    let past = past(&project);
    let removed = path("effects/old.json");
    let at = |revision| past.value(&removed, Revision(revision)).unwrap();
    assert_eq!(at(2), Known::Value(json!({ "x": 1 })));
    assert_eq!(at(3), Known::NoDocument);
    let merges = past.workspace_steps().iter();
    let merges = merges.filter(|step| matches!(step.what, WorkspaceChange::Merged { .. }));
    assert_eq!(merges.count(), 1);
    // That hub didn't keep them.
    assert_eq!(past.script(&ContentHash([0; 32])).unwrap(), None);
}
