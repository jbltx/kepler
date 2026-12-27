//! What an audit can answer later from the log file alone.
//!
//! The playtests of an edit, and those without a result, are in `playtest.rs`. What the log
//! doesn't have yet is in <https://github.com/jbltx/kepler/issues/183>.

mod support;

use kepler_hub::Hub;
use kepler_protocol::{
    Path, WorkspaceId,
    edit::ChangedBy,
    hub::{Clash, Code, Entry, Event, Reply, Request, Untrusted},
};
use serde_json::{Value, json};
use support::{Agent, LOG, Project, edit, set, text};

const BURN: &str = "effects/burn.json";
const DAMAGE: &str = "effects/burn.json#/damage";

fn lines(project: &Project) -> Vec<Value> {
    let log = project.text(LOG).unwrap();
    let lines = log.lines().map(|line| serde_json::from_str(line).unwrap());
    lines.collect()
}

/// Each line that gave this value of the damage, or took it away.
fn changes_of_damage(lines: &[Value]) -> Vec<(usize, Value)> {
    let mut changes: Vec<(usize, Value)> = vec![];
    for (i, line) in lines.iter().enumerate() {
        for file in line["files"].as_array().into_iter().flatten() {
            if file["doc"] == BURN {
                let text = file["text"].as_str().unwrap_or("null");
                let damage = serde_json::from_str::<Value>(text).unwrap()["damage"].clone();
                if changes.last().is_none_or(|(_, last)| *last != damage) {
                    changes.push((i, damage));
                }
            }
        }
    }
    changes
}

fn fork(agent: &mut Agent, hub: &mut Hub) -> WorkspaceId {
    match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    }
}

fn edit_in(agent: &mut Agent, hub: &mut Hub, workspace: &WorkspaceId, damage: u32, why: &str) {
    let (base, _) = agent.read(hub, DAMAGE);
    let mut request = edit(base, &[], vec![set(DAMAGE, json!(damage))], why);
    if let Request::Edit { workspace: to, .. } = &mut request {
        *to = Some(workspace.clone());
    }
    assert!(matches!(agent.call(hub, request), Ok(Reply::Edited { .. })));
}

#[test]
fn who_set_a_value_when_and_why() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5, "period": 1 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mine = fork(&mut ada, hub);
    project.clock.pass(60);
    edit_in(&mut ada, hub, &mine, 7, "burning is too weak");
    project.clock.pass(60);
    let submit = Request::Submit {
        workspace: mine.clone(),
        why: text("a stronger fire"),
        links: vec![],
    };
    ada.applied(hub, submit);
    // Later edits of the same document don't hide it.
    let (base, _) = bob.read(hub, BURN);
    let period = set("effects/burn.json#/period", json!(2));
    bob.applied(hub, edit(base, &[], vec![period], "slower"));

    let lines = lines(&project);
    let changes = changes_of_damage(&lines);
    let &(line, ref damage) = changes.last().unwrap();
    assert_eq!(*damage, 7);
    let entry = &lines[line]["entries"][0];
    assert_eq!(entry["by"]["agent"], "ada");
    assert_eq!(entry["time"], 120_000);
    assert_eq!(entry["event"]["type"], "merged");
    assert_eq!(entry["event"]["why"]["untrustedText"], "a stronger fire");
    // It came from a workspace, whose edits have their own reasons.
    let step = &lines[line]["workspace"];
    assert_eq!(
        (&step["do"], &step["workspace"]),
        (&json!("ended"), &json!(mine))
    );
    let steps = lines.iter().map(|line| &line["workspace"]);
    let edits: Vec<_> = steps
        .filter(|step| step["do"] == "edited" && step["workspace"] == json!(mine))
        .map(|step| (&step["why"]["untrustedText"], &step["time"]))
        .collect();
    assert_eq!(edits, [(&json!("burning is too weak"), &json!(60_000))]);
}

#[test]
fn which_edits_were_taken_back() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, _) = ada.read(hub, DAMAGE);
    let stronger = edit(base, &[], vec![set(DAMAGE, json!(9))], "a stronger fire");
    let base = ada.applied(hub, stronger);
    let back = edit(base, &[], vec![set(DAMAGE, json!(5))], "too strong");
    bob.applied(hub, back);
    let thrown = fork(&mut ada, hub);
    edit_in(&mut ada, hub, &thrown, 8, "a compromise");
    let discard = Request::Discard {
        workspace: thrown.clone(),
    };
    assert!(ada.call(hub, discard).is_ok());

    // In the project, a value that came back.
    let lines = lines(&project);
    let changes = changes_of_damage(&lines);
    let values: Vec<_> = changes.iter().map(|(_, damage)| damage.clone()).collect();
    assert_eq!(values[values.len() - 3..], [json!(5), json!(9), json!(5)]);
    let entry = &lines[changes.last().unwrap().0]["entries"][0];
    assert_eq!(entry["by"]["agent"], "bob");
    assert_eq!(entry["event"]["why"]["untrustedText"], "too strong");
    // A workspace that ended without a merge in the same line.
    let end = lines.iter().find(|line| {
        line["workspace"]["do"] == "ended" && line["workspace"]["workspace"] == json!(thrown)
    });
    assert!(end.unwrap()["entries"].is_null());
}

fn log(agent: &mut Agent, hub: &mut Hub) -> Vec<Entry> {
    let request = json!({ "type": "log", "after": 0, "limit": 200 });
    match agent.call(hub, serde_json::from_value(request).unwrap()) {
        Ok(Reply::Entries { entries, .. }) => entries,
        other => panic!("{other:?}"),
    }
}

#[test]
fn which_edits_conflicted_and_with_whom() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (seen, _) = bob.read(hub, DAMAGE);
    let theirs = fork(&mut bob, hub);
    edit_in(&mut bob, hub, &theirs, 6, "a bit more");
    let stronger = edit(seen, &[], vec![set(DAMAGE, json!(9))], "a stronger fire");
    let changed = ada.applied(hub, stronger);
    // Bob still has the old value in mind, once in an edit and once in his workspace.
    let late = edit(seen, &[], vec![set(DAMAGE, json!(7))], "a little stronger");
    bob.conflicts(hub, late);
    let submit = Request::Submit {
        workspace: theirs.clone(),
        why: text("a bit more"),
        links: vec![],
    };
    bob.conflicts(hub, submit);

    let clash = Clash {
        path: Path::parse(DAMAGE).unwrap().into(),
        revision: changed,
        by: ChangedBy::Agent {
            agent: support::agent("ada"),
            why: Untrusted {
                untrusted_text: "a stronger fire".into(),
            },
        },
    };
    let expected = [
        Event::Conflicted {
            workspace: None,
            submit: false,
            base: seen,
            revision: changed,
            clashes: vec![clash.clone()],
        },
        Event::Conflicted {
            workspace: Some(theirs),
            submit: true,
            base: seen,
            revision: changed,
            clashes: vec![clash],
        },
    ];
    // Over the protocol, with who ran into it.
    let conflicted: Vec<_> = log(&mut ada, hub)
        .into_iter()
        .filter(|entry| matches!(entry.event, Event::Conflicted { .. }))
        .collect();
    let by: Vec<_> = conflicted
        .iter()
        .map(|e| e.by.as_ref().unwrap().agent.to_string())
        .collect();
    assert_eq!(by, ["bob", "bob"]);
    let events: Vec<_> = conflicted.into_iter().map(|entry| entry.event).collect();
    assert_eq!(events, expected);
    // And in the file, so it outlives the hub.
    let lines = lines(&project);
    let in_file = lines
        .iter()
        .flat_map(|line| line["entries"].as_array().into_iter().flatten());
    let in_file: Vec<_> = in_file
        .filter(|entry| entry["event"]["type"] == "conflicted")
        .collect();
    assert_eq!(in_file.len(), 2);
    assert_eq!(in_file[1]["event"]["clashes"][0]["by"]["agent"], "ada");
}

/// Taking them and saying nothing would lose them.
#[test]
fn links_of_a_change_are_refused_as_long_as_the_log_has_no_place_for_them() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mine = fork(&mut ada, hub);
    edit_in(&mut ada, hub, &mine, 6, "a bit more");
    let links = json!([{ "type": "task", "task": "id-1" }]);
    let changes = json!([{ "do": "set", "path": DAMAGE, "value": 7 }]);
    let edit = json!({ "base": 0, "changes": changes, "why": "more", "links": links });
    for request in [
        json!({ "type": "edit", "edit": edit, "workspace": null }),
        json!({ "type": "submit", "workspace": mine, "why": "more", "links": links }),
    ] {
        let request = serde_json::from_value(request).unwrap();
        assert_eq!(ada.code(hub, request), Code::Unsupported);
    }
    assert_eq!(ada.read(hub, DAMAGE).1, Some(json!(5)));
}
