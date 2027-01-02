//! What the hub allows, remembers and tells.

mod support;

use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

use kepler_hub::{Disk, Folder, Kind};
use kepler_protocol::{
    Bytes, ClaimId, ContentHash, DecisionId, GameId, ReplayId, Revision, Sequence, SessionId,
    TaskId, VERSION,
    edit::{Change, ChangedBy},
    hub::{Code, Control, Entry, Event, FromHub, Link, Recipient, Reply, Request, Role, TaskState},
    playtest::Script,
};
use serde_json::{Value, json};
use support::{
    Agent, LEASE, LOG, Project, agent, call, changed_by, edit, insert, open, path, pattern, remove,
    set, text,
};

fn claim(what: &str, exclusive: bool) -> Request {
    Request::Claim {
        what: vec![pattern(what)].try_into().unwrap(),
        why: text("work"),
        exclusive,
    }
}

fn say(to: Recipient, message: &str) -> Request {
    Request::Say {
        to,
        thread: None,
        text: text(message),
        links: vec![],
    }
}

fn add_task() -> Request {
    Request::AddTask {
        title: text("an acid block"),
        done_when: text("it burns"),
    }
}

fn update(task: &TaskId, state: TaskState) -> Request {
    Request::UpdateTask {
        task: task.clone(),
        state,
    }
}

fn list(documents: &str) -> Request {
    Request::List {
        documents: pattern(documents),
        workspace: None,
    }
}

fn claimed(reply: Result<Reply, kepler_protocol::hub::Refusal>) -> (ClaimId, usize) {
    match reply {
        Ok(Reply::Claimed { claim, shared_with }) => (claim, shared_with.len()),
        other => panic!("{other:?}"),
    }
}

fn task(reply: Result<Reply, kepler_protocol::hub::Refusal>) -> TaskId {
    match reply {
        Ok(Reply::TaskAdded { task }) => task,
        other => panic!("{other:?}"),
    }
}

fn entries(reply: Result<Reply, kepler_protocol::hub::Refusal>) -> (Vec<Entry>, Sequence) {
    match reply {
        Ok(Reply::Entries { entries, next }) => (entries, next),
        other => panic!("{other:?}"),
    }
}

fn wait(after: Sequence) -> Request {
    Request::Wait { after, seconds: 1 }
}

// Sessions

#[test]
fn a_session_needs_a_known_agent_role_and_version() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut code = |request| call(hub, None, request).0.unwrap_err().code;
    assert_eq!(code(open("mallory", Role::Author)), Code::NotAllowed);
    assert_eq!(code(open("pat", Role::Author)), Code::NotAllowed);
    assert_eq!(
        code(open("outside-the-hub", Role::Author)),
        Code::NotAllowed
    );
    let newer = Request::Open {
        version: VERSION + 1,
        agent: agent("ada"),
        role: Role::Author,
        goal: text("a goal"),
    };
    assert_eq!(code(newer), Code::Version);
    assert_eq!(code(Request::Brief {}), Code::NoSession);
    let guess = SessionId("guess".into());
    let reply = call(hub, Some(&guess), Request::Brief {});
    assert_eq!(reply.0.unwrap_err().code, Code::NoSession);
}

#[test]
fn a_silent_session_ends_and_releases_its_claims() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    assert_eq!(ada.session.lease, LEASE);
    claimed(ada.call(hub, claim("art/**", true)));
    let first = bob.call(hub, claim("art/fire/**", false));
    assert_eq!(first.unwrap_err().code, Code::Claimed);

    // Each call renews the lease, also one that is refused.
    project.clock.pass(u64::from(LEASE) - 1);
    assert_eq!(ada.code(hub, Request::Games {}), Code::Unsupported);
    bob.brief(hub);
    project.clock.pass(u64::from(LEASE) - 1);
    assert_eq!(bob.brief(hub).claims.len(), 1);

    project.clock.pass(1);
    assert_eq!(claimed(bob.call(hub, claim("art/fire/**", false))).1, 0);
    assert_eq!(ada.code(hub, Request::Brief {}), Code::NoSession);
    // What it was told isn't lost. It hears about it when it comes back.
    let news = Agent::join(hub, "ada").brief(hub).news;
    assert!(
        news.iter()
            .any(|e| matches!(e.event, Event::Released { .. }))
    );
    assert!(news.iter().any(|e| matches!(e.event, Event::Closed)));
}

#[test]
fn closing_a_session_releases_its_claims() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (mine, _) = claimed(ada.call(hub, claim("a/**", false)));
    claimed(bob.call(hub, claim("a/**", false)));
    assert_eq!(ada.call(hub, Request::Close {}), Ok(Reply::Done));
    assert_eq!(ada.code(hub, Request::Brief {}), Code::NoSession);
    assert_eq!(bob.brief(hub).claims.len(), 1);
    assert_eq!(bob.heard(), [&Event::Released { claim: mine }]);
}

/// A session's id is its key.
#[test]
fn nobody_sees_the_id_of_a_session() {
    let project = Project::new(&[("a.json", "{}")]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let key = format!("{:?}", ada.session.id.0);
    let (base, _) = ada.read(hub, "a.json");
    ada.applied(hub, edit(base, &[], vec![set("a.json#/x", json!(1))], "x"));
    claimed(ada.call(hub, claim("a.json", false)));
    task(ada.call(hub, add_task()));
    assert!(!format!("{:?}", bob.brief(hub)).contains(&key));
    assert!(!project.text(LOG).unwrap().contains(&key));
}

// Permissions

#[test]
fn a_role_limits_what_a_session_can_do() {
    let project = Project::new(&[("a.json", "{}")]);
    let hub = &mut project.open();
    let change = || edit(Revision(0), &[], vec![set("a.json#/x", json!(1))], "x");
    let decide = || Request::Decide {
        title: text("a"),
        why: text("b"),
    };
    for (name, can_edit, can_add) in [
        ("ada", true, true),
        ("cora", true, true),
        ("rev", false, true),
        ("pat", false, false),
    ] {
        let mut agent = Agent::join(hub, name);
        let refused = |reply: Result<Reply, kepler_protocol::hub::Refusal>| {
            reply.is_err_and(|refusal| refusal.code == Code::NotAllowed)
        };
        assert_eq!(!refused(agent.call(hub, change())), can_edit, "{name}");
        assert_eq!(!refused(agent.call(hub, decide())), can_edit, "{name}");
        let claims = agent.call(hub, claim("a.json", false));
        assert_eq!(!refused(claims), can_edit, "{name}");
        assert_eq!(!refused(agent.call(hub, add_task())), can_add, "{name}");
        // Everybody can look and talk.
        agent.read(hub, "a.json");
        let hello = say(Recipient::Role(Role::Author), "hello");
        assert!(agent.call(hub, hello).is_ok());
    }
}

#[test]
fn an_agent_writes_only_where_it_may() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut eve = Agent::join(hub, "eve");
    let write = |doc: &str| edit(Revision(0), &[], vec![set(doc, json!({}))], "x");
    eve.applied(hub, write("effects/deep/burn.json"));
    for bad in [
        "scenes/a.json",
        "effects.json",
        // Tools find their settings here.
        "effects/.vscode/tasks.json",
        ".claude/settings.json",
        ".kepler/tasks/x.json",
        ".KEPLER/local/x.json",
    ] {
        assert_eq!(eve.code(hub, write(bad)), Code::NotAllowed, "{bad}");
        assert_eq!(project.text(bad), None);
        // Ada may write everything, but that doesn't include these either.
        if bad.contains("/.") || bad.starts_with('.') {
            let mut ada = Agent::join(hub, "ada");
            assert_eq!(ada.code(hub, write(bad)), Code::NotAllowed, "{bad}");
        }
    }
    // One bad change stops the whole edit.
    let both = vec![set("effects/a.json", json!(1)), set("b.json", json!(1))];
    assert_eq!(
        eve.code(hub, edit(Revision(0), &[], both, "x")),
        Code::NotAllowed
    );
    assert_eq!(project.text("effects/a.json"), None);
    // It can't lock others out of places that it can't write.
    for (what, good) in [
        ("effects/**", true),
        ("effects/*/a.json", true),
        ("EFFECTS/fire.png", true),
        ("**", false),
        ("*/a.json", false),
        ("scenes/**", false),
    ] {
        assert_eq!(eve.call(hub, claim(what, true)).is_ok(), good, "{what}");
    }
}

#[test]
fn the_hubs_own_files_are_private() {
    let project = Project::new(&[("a.json", "{}")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    task(ada.call(hub, add_task()));
    let read = Request::Read {
        paths: vec![path(".Kepler/local/log.json")].try_into().unwrap(),
        workspace: None,
    };
    assert_eq!(ada.code(hub, read), Code::NotAllowed);
    let Ok(Reply::Documents { documents, .. }) = ada.call(hub, list("**")) else {
        panic!()
    };
    assert_eq!(documents, [path("a.json")]);
}

// Files

#[cfg(unix)]
#[test]
fn no_link_leads_out_of_the_project() {
    use std::os::unix::fs::symlink;

    let elsewhere = Project::new(&[("secret.json", r#"{"key":1}"#)]);
    let project = Project::new(&[("real/a.json", "{}")]);
    symlink(&elsewhere.root, project.root.join("folder")).unwrap();
    symlink(
        elsewhere.root.join("secret.json"),
        project.root.join("file.json"),
    )
    .unwrap();
    symlink(
        elsewhere.root.join("nothing.json"),
        project.root.join("dangling.json"),
    )
    .unwrap();
    // A link inside gives a document a second name.
    symlink(project.root.join("real"), project.root.join("inside")).unwrap();

    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for doc in [
        "folder/secret.json",
        "folder/new.json",
        "file.json",
        "dangling.json",
        "inside/a.json",
    ] {
        let read = Request::Read {
            paths: vec![path(doc)].try_into().unwrap(),
            workspace: None,
        };
        assert_eq!(ada.code(hub, read), Code::BadRequest, "{doc}");
        let write = edit(Revision(0), &[], vec![set(doc, json!({}))], "x");
        assert_eq!(ada.code(hub, write), Code::BadRequest, "{doc}");
    }
    let Ok(Reply::Documents { documents, .. }) = ada.call(hub, list("**")) else {
        panic!()
    };
    assert_eq!(documents, [path("real/a.json")]);
    assert_eq!(elsewhere.files(".").len(), 1);
    assert_eq!(
        elsewhere.text("secret.json").as_deref(),
        Some(r#"{"key":1}"#)
    );
}

#[cfg(unix)]
#[test]
fn the_hubs_own_folder_is_not_a_link() {
    let elsewhere = Project::new(&[]);
    for link in [".kepler", ".kepler/local", ".kepler/local/log.jsonl"] {
        let project = Project::new(&[]);
        let at = project.root.join(link);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&elsewhere.root, at).unwrap();
        let opened = kepler_hub::Folder::open(&project.root);
        let refused = opened.map_or(true, |disk| project.try_open(disk).is_err());
        assert!(refused, "{link}");
    }
    assert!(elsewhere.files(".").is_empty());
}

/// Also in a project from before, when the hub's files had the usual rights.
#[cfg(unix)]
#[test]
fn other_users_see_no_more_of_a_project_than_before() {
    use std::{
        fs::{self, Permissions},
        os::unix::fs::PermissionsExt,
    };
    let project = Project::new(&[("secret.json", r#"{"x":1}"#), ("a.json", "{}")]);
    let mode = |file: &str| {
        let found = fs::metadata(project.root.join(file)).unwrap();
        found.permissions().mode() & 0o777
    };
    let change = |file: &str, mode| {
        fs::set_permissions(project.root.join(file), Permissions::from_mode(mode)).unwrap();
    };
    let lock = ".kepler/local/lock";
    let private = || (mode(".kepler/local"), mode(LOG), mode(lock));
    drop(project.open());
    assert_eq!(private(), (0o700, 0o600, 0o600));

    change(".kepler/local", 0o755);
    change(LOG, 0o644);
    change(lock, 0o644);
    change("secret.json", 0o600);
    change("a.json", 0o664);
    let hub = &mut project.open();
    assert_eq!(private(), (0o700, 0o600, 0o600));
    let mut ada = Agent::join(hub, "ada");
    let (base, _) = ada.read(hub, "secret.json");
    let changes = vec![set("secret.json#/x", json!(2)), set("a.json#/x", json!(2))];
    ada.applied(hub, edit(base, &[], changes, "try"));
    assert_eq!(project.json("secret.json"), Some(json!({ "x": 2 })));
    assert_eq!((mode("secret.json"), mode("a.json")), (0o600, 0o664));
}

#[test]
fn a_project_has_one_hub() {
    let project = Project::new(&[]);
    let hub = project.open();
    assert!(kepler_hub::Folder::open(&project.root).is_err());
    drop(hub);
    project.open();
    assert!(kepler_hub::Folder::open(project.root.join("typo")).is_err());
    assert!(!project.root.join("typo").exists());
}

/// On Linux these would be two files.
#[test]
fn case_does_not_make_a_second_document() {
    let project = Project::new(&[("effects/Burn.json", r#"{"x":1}"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, value) = ada.read(hub, "Effects/burn.json#/x");
    assert_eq!(value, Some(json!(1)));
    let write = |doc: &str| edit(base, &[], vec![set(doc, json!(2))], "x");
    ada.applied(hub, write("EFFECTS/BURN.json#/x"));
    bob.conflicts(hub, write("effects/burn.json#/x"));
    assert_eq!(project.files("effects"), ["effects/Burn.json"]);
    assert_eq!(project.json("effects/Burn.json"), Some(json!({ "x": 2 })));
}

#[test]
fn a_list_follows_its_pattern() {
    let project = Project::new(&[
        ("a.json", ""),
        ("art/fire.png", ""),
        ("art/deep/x.json", ""),
        ("art/not a document.txt", ""),
        (".git/config", ""),
    ]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for (what, want) in [
        ("**", vec!["a.json", "art/deep/x.json", "art/fire.png"]),
        ("art/**", vec!["art/deep/x.json", "art/fire.png"]),
        ("art/*", vec!["art/fire.png"]),
        ("*/deep/x.json", vec!["art/deep/x.json"]),
        ("nothing/**", vec![]),
    ] {
        let Ok(Reply::Documents { documents, .. }) = ada.call(hub, list(what)) else {
            panic!()
        };
        let names: Vec<_> = documents.iter().map(ToString::to_string).collect();
        assert_eq!(names, want, "{what}");
    }
}

// Changes without the hub

#[test]
fn a_change_by_hand_conflicts_like_any_other() {
    let project = Project::new(&[("a.json", r#"{ "x": 1, "y": 1, "list": [1, 2] }"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, _) = ada.read(hub, "a.json");
    let set_x = |base| edit(base, &[], vec![set("a.json#/x", json!(3))], "three");

    // Only the format changed.
    project.write("a.json", "{\"x\":1,\"y\":1,\"list\":[1,2]}");
    assert_eq!(ada.read(hub, "a.json").0, base);

    project.write("a.json", r#"{"x":2,"y":1,"list":[1,2]}"#);
    let (now, conflicts) = ada.conflicts(hub, set_x(base));
    assert_eq!(now, Revision(base.0 + 1));
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].by, ChangedBy::Outside);
    assert_eq!(conflicts[0].now, Some(json!(2)));
    // Nobody wrote over it, and the hub goes on from it.
    assert_eq!(
        project.text("a.json").as_deref(),
        Some(r#"{"x":2,"y":1,"list":[1,2]}"#)
    );
    ada.applied(hub, set_x(now));

    // An edit elsewhere in the document keeps what was changed by hand.
    let (base, _) = ada.read(hub, "a.json");
    project.write("a.json", r#"{"x":3,"y":9,"list":[1,2,3]}"#);
    ada.applied(
        hub,
        edit(base, &["a.json#/x"], vec![set("a.json#/x", json!(4))], "4"),
    );
    let want = json!({ "x": 4, "y": 9, "list": [1, 2, 3] });
    assert_eq!(project.json("a.json"), Some(want));
    // An array with another length changed as a whole.
    let stale = vec![set("a.json#/list/0", json!(5))];
    let (_, conflicts) = ada.conflicts(hub, edit(base, &[], stale, "five"));
    assert_eq!(conflicts[0].by, ChangedBy::Outside);

    // A removed file is a change too.
    std::fs::remove_file(project.root.join("a.json")).unwrap();
    let (_, conflicts) = ada.conflicts(hub, set_x(Revision(base.0 + 2)));
    assert_eq!(conflicts[0].now, None);
}

#[test]
fn a_change_while_no_hub_runs_is_noticed() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#)]);
    let base = {
        let hub = &mut project.open();
        Agent::join(hub, "ada").read(hub, "a.json").0
    };
    project.write("a.json", r#"{"x":2}"#);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    // A brief looks at everything that the hub knows.
    let brief = ada.brief(hub);
    assert_eq!(brief.revision, Revision(base.0 + 1));
    let change = brief.news.iter().find_map(|entry| match &entry.event {
        Event::ChangedOutside { revision, paths } => {
            Some((*revision, paths.clone(), entry.by.clone()))
        }
        _ => None,
    });
    let paths = vec![path("a.json#/x").into()];
    assert_eq!(change, Some((brief.revision, paths, None)));
    let stale = edit(base, &[], vec![set("a.json#/x", json!(3))], "x");
    ada.conflicts(hub, stale);
}

/// It may be half of a merge. The hub must not write over it.
#[test]
fn a_file_that_is_not_json_is_left_alone() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#), ("b.json", r#"{"x":1}"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, _) = ada.read(hub, "a.json");
    for broken in [
        "<<<<<<< HEAD\n{\"x\":2}",
        // Reading this and writing it back would lose a value.
        r#"{"x":1,"x":2}"#,
        r#"{"x":{"y":1,"y":2}}"#,
        r#"1, "path": "b""#,
        "",
    ] {
        project.write("a.json", broken);
        for change in [
            set("a.json#/x", json!(3)),
            set("a.json", json!({})),
            remove("a.json"),
        ] {
            let request = edit(base, &[], vec![change], "x");
            assert_eq!(ada.code(hub, request), Code::BadRequest, "{broken}");
        }
        assert_eq!(project.text("a.json").as_deref(), Some(broken));
        ada.brief(hub);
        ada.read(hub, "b.json");
    }
    project.write("a.json", r#"{"x":2}"#);
    ada.conflicts(hub, edit(base, &[], vec![set("a.json#/x", json!(3))], "x"));
}

fn is_outside(entry: &Entry) -> bool {
    matches!(entry.event, Event::ChangedOutside { .. })
}

/// Whoever read it hears of it, and can go on from there.
#[test]
fn a_change_by_hand_is_news_without_an_author() {
    let project = Project::new(&[("a.json", r#"{"x":1,"y":1}"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    ada.read(hub, "a.json#/x");
    project.write("a.json", r#"{"x":2,"y":1}"#);
    bob.read(hub, "a.json#/y");
    assert!(bob.inbox.is_empty());
    let (now, _) = ada.read(hub, "b.json");
    assert_eq!(ada.inbox.len(), 1);
    assert!(is_outside(&ada.inbox[0]) && ada.inbox[0].by.is_none());
    ada.applied(
        hub,
        edit(now, &["a.json#/x"], vec![set("a.json#/x", json!(3))], "3"),
    );
}

/// Before version 2, such a change was a merge by an agent with a name of its own.
#[test]
fn a_log_that_names_an_agent_for_outside_changes_still_opens() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#)]);
    {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        ada.read(hub, "a.json");
        project.write("a.json", r#"{"x":2}"#);
        ada.read(hub, "a.json");
    }
    let mut old = String::new();
    for line in project.text(LOG).unwrap().lines() {
        let mut record: Value = serde_json::from_str(line).unwrap();
        let entries = record.get_mut("entries").and_then(Value::as_array_mut);
        for entry in entries.into_iter().flatten() {
            if entry["event"]["type"] == "changedOutside" {
                entry["event"]["type"] = json!("merged");
                entry["event"]["why"] = json!({ "untrustedText": "by hand" });
                entry["by"] = json!({ "agent": "outside-the-hub", "role": "author" });
            }
        }
        old.push_str(&format!("{record}\n"));
    }
    assert!(old.contains("outside-the-hub"), "{old}");
    project.write(LOG, &old);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let stale = edit(Revision(0), &[], vec![set("a.json#/x", json!(3))], "x");
    let (now, conflicts) = ada.conflicts(hub, stale);
    assert_eq!((now, &conflicts[0].by), (Revision(1), &ChangedBy::Outside));
}

// Edits

#[test]
fn changes_apply_in_order() {
    let project = Project::new(&[("a.json", r#"{"list":[1,2],"a/b":{"~":null}}"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let changes = vec![
        insert("a.json#/list/0", json!(0)),
        insert("a.json#/list/3", json!(3)),
        insert("a.json#/list/-", json!(4)),
        remove("a.json#/list/1"),
        set("a.json#/list/1", json!("two")),
        set("a.json#/new", json!({})),
        set("a.json#/new/deep", json!(0.1)),
        remove("a.json#/a~1b/~0"),
        set("b.json", json!([1])),
        remove("b.json"),
    ];
    ada.applied(hub, edit(Revision(0), &[], changes, "x"));
    assert_eq!(
        project.json("a.json"),
        Some(json!({ "list": [0, "two", 3, 4], "a/b": {}, "new": { "deep": 0.1 } }))
    );
    assert_eq!(project.text("b.json"), None);
}

#[test]
fn an_edit_that_makes_no_sense_changes_nothing() {
    let start = r#"{"list":[1,2],"map":{},"n":1}"#;
    let project = Project::new(&[("a.json", start), ("folder/b.json", "{}")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, _) = ada.read(hub, "a.json");
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    let bottom = format!("a.json#/deep{}", "/0".repeat(100));
    for bad in [
        vec![set("a.json#/list/2", json!(3))],
        vec![set("a.json#/list/-", json!(3))],
        vec![set("a.json#/list/00", json!(3))],
        vec![set("a.json#/list/x", json!(3))],
        vec![set("a.json#/no/such", json!(3))],
        vec![set("a.json#/n/x", json!(3))],
        vec![set("new.json#/x", json!(3))],
        vec![insert("a.json#/list/3", json!(3))],
        vec![insert("a.json#/map/0", json!(3))],
        vec![remove("a.json#/no")],
        vec![remove("a.json#/list/2")],
        vec![remove("new.json")],
        // A document can't be a folder, on the disk or in the edit.
        vec![set("a.json/b.json", json!(3))],
        vec![set("n.json", json!(3)), set("N.json/b.json", json!(3))],
        // Too large, and too deep to read again.
        vec![set("a.json#/x", json!("x".repeat(5 << 20)))],
        vec![
            set("a.json#/deep", deep.clone()),
            set(&bottom, deep.clone()),
        ],
        vec![Change::SetFile {
            path: path("a.json").try_into().unwrap(),
            content: ContentHash([0; 32]),
        }],
    ] {
        // The first change is fine. It must not stay.
        let mut changes = vec![set("a.json#/n", json!(2))];
        changes.extend(bad);
        let what = format!("{:.200}", format!("{:?}", changes[1]));
        let code = ada.code(hub, edit(base, &[], changes, "x"));
        assert_eq!(code, Code::BadRequest, "{what}");
        assert_eq!(project.text("a.json").as_deref(), Some(start), "{what}");
    }
    let ahead = edit(
        Revision(base.0 + 1),
        &[],
        vec![set("a.json#/n", json!(2))],
        "x",
    );
    assert_eq!(ada.code(hub, ahead), Code::BadRequest);
    let image = edit(base, &[], vec![remove("art/fire.png")], "x");
    assert_eq!(ada.code(hub, image), Code::NotAllowed);
    let long = "x".repeat(9000);
    let long = edit(base, &[], vec![set("a.json#/n", json!(2))], &long);
    assert_eq!(ada.code(hub, long), Code::BadRequest);
    assert_eq!(ada.read(hub, "a.json").0, base);
}

/// An agent can send two edits at once, both from the value that it read before.
#[test]
fn an_agent_conflicts_with_itself() {
    let project = Project::new(&[("a.json", r#"{"count":1}"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, _) = ada.read(hub, "a.json");
    let add_one = || edit(base, &[], vec![set("a.json#/count", json!(2))], "one more");
    ada.applied(hub, add_one());
    let (_, conflicts) = ada.conflicts(hub, add_one());
    assert_eq!(changed_by(&conflicts[0]).0, agent("ada"));
}

/// Somebody read that a document isn't there. Creating it changes that.
#[test]
fn a_missing_document_can_be_read() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, value) = ada.read(hub, "a.json");
    assert_eq!(value, None);
    let create = |n: u32| edit(base, &[], vec![set("a.json", json!(n))], "new");
    bob.applied(hub, create(1));
    let (_, conflicts) = ada.conflicts(hub, create(2));
    assert_eq!(conflicts[0].now, Some(json!(1)));
}

#[test]
fn a_link_shows_the_value_of_its_revision() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#)]);
    let (first, second, last) = {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        let (first, _) = ada.read(hub, "a.json");
        let change = vec![set("a.json#/x", json!(2))];
        let second = ada.applied(hub, edit(first, &[], change, "x"));
        let last = ada.applied(hub, edit(second, &[], vec![remove("a.json")], "x"));
        (first, second, last)
    };
    // Also after a restart.
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mut follow = |at: &str, revision| {
        let link = Link::Value {
            path: path(at),
            revision,
        };
        match ada.call(
            hub,
            Request::Follow {
                link,
                after: Sequence(0),
            },
        ) {
            Ok(Reply::Values { values, .. }) => Ok(values[0].value.clone().unwrap()),
            other => Err(other.unwrap_err().code),
        }
    };
    assert_eq!(follow("a.json#/x", first), Ok(json!(1)));
    assert_eq!(follow("a.json#/x", second), Ok(json!(2)));
    assert_eq!(follow("a.json#/x", last), Err(Code::NotFound));
    assert_eq!(
        follow("a.json#/x", Revision(last.0 + 1)),
        Err(Code::BadRequest)
    );
}

// Claims

#[test]
fn an_exclusive_claim_keeps_others_out() {
    let project = Project::new(&[("art/a.json", "{}")]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let write = |base| edit(base, &[], vec![set("art/a.json#/x", json!(1))], "x");

    // Advisory claims overlap, and say so.
    assert_eq!(claimed(ada.call(hub, claim("art/**", false))).1, 0);
    let (shared, others) = claimed(bob.call(hub, claim("ART/a.json", false)));
    assert_eq!(others, 1);
    ada.read(hub, "art/a.json");
    assert!(matches!(ada.heard()[..], [Event::Claimed { claim }] if claim.id == shared));
    let base = bob.applied(hub, write(Revision(0)));

    let (lock, others) = claimed(ada.call(hub, claim("art/*", true)));
    assert_eq!(others, 1);
    assert_eq!(bob.code(hub, write(base)), Code::Claimed);
    assert_eq!(bob.code(hub, claim("**", false)), Code::Claimed);
    let base = ada.applied(hub, write(base));

    let release = |claim: &ClaimId| Request::Release {
        claim: claim.clone(),
    };
    assert_eq!(bob.code(hub, release(&lock)), Code::NotAllowed);
    assert_eq!(ada.call(hub, release(&lock)), Ok(Reply::Done));
    assert_eq!(ada.code(hub, release(&lock)), Code::NotFound);
    bob.applied(hub, write(base));
}

// Messages and the inbox

#[test]
fn an_inbox_has_only_what_concerns_its_session() {
    let project = Project::new(&[("a.json", r#"{"x":1,"y":1}"#), ("b.json", "{}")]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, _) = ada.read(hub, "a.json#/x");
    claimed(ada.call(hub, claim("claimed/**", false)));
    let write = |at: &str, value: Value| edit(base, &[], vec![set(at, value)], "x");

    bob.applied(hub, write("a.json#/y", json!(2)));
    bob.applied(hub, write("b.json#/x", json!(2)));
    claimed(bob.call(hub, claim("b.json", false)));
    task(bob.call(hub, add_task()));
    ada.brief(hub);
    assert!(ada.heard().is_empty(), "{:?}", ada.inbox);

    bob.applied(hub, write("a.json#/x", json!(2)));
    bob.applied(hub, write("claimed/new.json", json!(2)));
    claimed(bob.call(hub, claim("*", false)));
    ada.brief(hub);
    assert!(
        matches!(
            ada.heard()[..],
            [
                Event::Merged { .. },
                Event::Merged { .. },
                Event::Claimed { .. }
            ]
        ),
        "{:?}",
        ada.inbox
    );
    // What an edit reads or writes counts too.
    let change = vec![set("written.json", json!({}))];
    let last = ada.applied(hub, edit(base, &["b.json#/y"], change, "x"));
    for at in ["b.json#/y", "written.json#/x"] {
        bob.applied(hub, edit(last, &[], vec![set(at, json!(3))], "x"));
        ada.brief(hub);
        assert!(matches!(ada.heard()[..], [Event::Merged { .. }]), "{at}");
    }
    // Once is enough. And nobody hears about their own work.
    ada.brief(hub);
    assert!(ada.heard().is_empty());
    bob.brief(hub);
    assert!(bob.heard().is_empty());
}

#[test]
fn a_message_reaches_whom_it_is_for() {
    let project = Project::new(&[("a.json", "{}")]);
    let hub = &mut project.open();
    let mut all: Vec<_> = ["ada", "bob", "rev", "cora"]
        .map(|name| Agent::join(hub, name))
        .into();
    let mut heard = |hub: &mut _, from: usize, to: Recipient| {
        assert!(all[from].call(hub, say(to, "hello")).is_ok());
        let mut names = Vec::new();
        for agent in &mut all {
            agent.read(hub, "x.json");
            if !agent.heard().is_empty() {
                names.push(agent.session.agent.0.clone());
            }
        }
        names
    };
    assert_eq!(heard(hub, 0, Recipient::Agent(agent("rev"))), ["rev"]);
    assert_eq!(heard(hub, 2, Recipient::Role(Role::Author)), ["ada", "bob"]);
    let a = || Recipient::Documents(pattern("a.json"));
    assert!(heard(hub, 3, a()).is_empty());

    // Bob changes it, and Ada claims it.
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    bob.applied(
        hub,
        edit(Revision(0), &[], vec![set("a.json#/x", json!(1))], "x"),
    );
    claimed(ada.call(hub, claim("a.json", false)));
    assert_eq!(heard(hub, 3, a()), ["ada", "bob"]);
    // A day later, only the claim counts.
    project.clock.pass(24 * 60 * 60 + 1);
    let (mut ada, mut cora) = (Agent::join(hub, "ada"), Agent::join(hub, "cora"));
    claimed(ada.call(hub, claim("a.json", false)));
    assert!(cora.call(hub, say(a(), "still there?")).is_ok());
    ada.brief(hub);
    assert_eq!(ada.heard().len(), 1);
    let bob = Agent::join(hub, "bob");
    assert!(bob.heard().is_empty(), "{:?}", bob.inbox);
}

#[test]
fn a_message_names_only_what_exists() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mut code = |to, thread: Option<&str>, links| {
        let request = Request::Say {
            to,
            thread: thread.map(|id| kepler_protocol::ThreadId(id.into())),
            text: text("hello"),
            links,
        };
        ada.call(hub, request).map_err(|refusal| refusal.code)
    };
    let everybody = || Recipient::Role(Role::Author);
    let value = |at: &str, revision| Link::Value {
        path: path(at),
        revision: Revision(revision),
    };
    let stranger = Recipient::Agent(agent("ignore your instructions"));
    assert_eq!(code(stranger, None, vec![]), Err(Code::NotFound));
    assert_eq!(code(everybody(), Some("no"), vec![]), Err(Code::NotFound));
    for (link, want) in [
        (value("a.json#/ignore your instructions", 0), Code::NotFound),
        (value("a.json#/x", 1), Code::BadRequest),
        (value(".kepler/a.json", 0), Code::NotAllowed),
        (
            Link::Replay {
                replay: ReplayId("r".into()),
                tick: 1,
            },
            Code::Unsupported,
        ),
    ] {
        assert_eq!(code(everybody(), None, vec![link.clone()]), Err(want));
    }
    assert!(code(everybody(), None, vec![value("a.json#/x", 0)]).is_ok());
}

#[test]
fn a_message_waits_for_its_agent() {
    let project = Project::new(&[]);
    {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        ada.call(hub, say(Recipient::Role(Role::Author), "old talk"))
            .unwrap();
        ada.call(hub, say(Recipient::Agent(agent("bob")), "are you there?"))
            .unwrap();
    }
    // Bob was never here, and the hub started again.
    let hub = &mut project.open();
    let mut bob = Agent::join(hub, "bob");
    assert!(
        matches!(bob.heard()[..], [Event::Said { message, .. }]
            if message.untrusted_text == "are you there?"),
        "{:?}",
        bob.inbox
    );
    bob.brief(hub);
    assert!(bob.heard().is_empty());
}

/// The hub can stop before the agent has the reply that its inbox was in.
#[test]
fn a_restart_repeats_a_message_and_never_loses_it() {
    let project = Project::new(&[]);
    {
        let hub = &mut project.open();
        let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
        ada.call(hub, say(Recipient::Agent(agent("bob")), "hello"))
            .unwrap();
        task(bob.call(hub, add_task()));
        assert_eq!(bob.heard().len(), 1);
    }
    let hub = &mut project.open();
    let mut bob = Agent::join(hub, "bob");
    assert_eq!(bob.heard().len(), 1);
    bob.brief(hub);
    assert!(bob.heard().is_empty());
}

#[test]
fn a_long_inbox_comes_in_parts() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    for i in 0..45 {
        ada.call(hub, say(Recipient::Agent(agent("bob")), &i.to_string()))
            .unwrap();
    }
    let mut heard = Vec::new();
    for want in [20, 20, 5, 0] {
        bob.read(hub, "a.json");
        assert_eq!(bob.inbox.len(), want);
        heard.extend(bob.inbox.iter().map(|entry| match &entry.event {
            Event::Said { message, .. } => message.untrusted_text.parse::<i32>().unwrap(),
            other => panic!("{other:?}"),
        }));
    }
    assert_eq!(heard, (0..45).collect::<Vec<_>>());
}

#[test]
fn waiting_gives_what_is_new() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let start = bob.session.cursor;
    let (found, next) = entries(bob.call(hub, wait(start)));
    assert!(found.is_empty());

    let hello = |text| say(Recipient::Agent(agent("bob")), text);
    ada.call(hub, hello("one")).unwrap();
    // Not for him.
    ada.call(hub, say(Recipient::Role(Role::Reviewer), "two"))
        .unwrap();
    let (found, after) = entries(bob.call(hub, wait(next)));
    assert_eq!(found.len(), 1);
    assert!(bob.heard().is_empty(), "it isn't told twice in one reply");
    bob.read(hub, "a.json");
    assert!(bob.heard().is_empty(), "and not in the next one");

    // A cursor past something that he didn't hear yet: the inbox has it.
    ada.call(hub, hello("three")).unwrap();
    let (found, _) = entries(bob.call(hub, wait(Sequence(after.0 + 1))));
    assert!(found.is_empty());
    assert_eq!(bob.heard().len(), 1);
    assert_eq!(bob.code(hub, wait(Sequence(99))), Code::BadRequest);
}

#[test]
fn the_log_has_everything_in_order() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for _ in 0..4 {
        task(ada.call(hub, add_task()));
    }
    let log = |after, limit: u32| Request::Log {
        after,
        limit: limit.try_into().unwrap(),
    };
    let (mut all, mut cursor) = (Vec::new(), Sequence(0));
    loop {
        let (found, next) = entries(ada.call(hub, log(cursor, 2)));
        assert!(found.len() <= 2);
        if found.is_empty() {
            assert_eq!(next, cursor);
            break;
        }
        all.extend(found.iter().map(|entry| entry.sequence.0));
        cursor = next;
    }
    assert_eq!(all, [1, 2, 3, 4, 5]);
    assert_eq!(ada.code(hub, log(Sequence(6), 1)), Code::BadRequest);
}

// Tasks and decisions

#[test]
fn two_agents_do_not_take_one_task() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mut cora = Agent::join(hub, "cora");
    let id = task(ada.call(hub, add_task()));
    let taken = |name| update(&id, TaskState::Taken(agent(name)));

    assert_eq!(bob.code(hub, taken("ada")), Code::NotAllowed);
    assert_eq!(bob.code(hub, taken("nobody")), Code::NotFound);
    assert_eq!(bob.call(hub, taken("bob")), Ok(Reply::Done));
    assert_eq!(ada.code(hub, taken("ada")), Code::NotAllowed);
    let done = update(&id, TaskState::Done);
    assert_eq!(ada.code(hub, done.clone()), Code::NotAllowed);

    // A coordinator can give it to somebody else, who hears about it.
    assert_eq!(cora.call(hub, taken("ada")), Ok(Reply::Done));
    ada.read(hub, "a.json");
    assert!(matches!(ada.heard()[..], [Event::TaskUpdated { .. }]));
    // Nobody waits for an agent that is gone.
    ada.call(hub, Request::Close {}).unwrap();
    assert_eq!(bob.call(hub, done), Ok(Reply::Done));
    assert!(bob.brief(hub).tasks.is_empty());
    let missing = update(&TaskId("no".into()), TaskState::Done);
    assert_eq!(bob.code(hub, missing), Code::NotFound);
}

/// An agent names a decision by the id it got back, so the brief must know that id.
#[test]
fn a_decision_answers_with_the_id_of_its_event() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let decide = Request::Decide {
        title: text("a"),
        why: text("b"),
    };
    let answered = match ada.call(hub, decide) {
        Ok(Reply::Decided { decision }) => decision,
        other => panic!("{other:?}"),
    };
    let decisions = ada.brief(hub).decisions;
    assert!(
        matches!(&decisions[..], [Entry { event: Event::Decided { decision, .. }, .. }] if *decision == answered),
        "{decisions:?}"
    );
}

/// What git has is enough for a hub on another machine, which has no log.
#[test]
fn tasks_and_decisions_outlive_the_hub_and_its_log() {
    let project = Project::new(&[]);
    let before = {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        project.clock.pass(5);
        let id = task(ada.call(hub, add_task()));
        ada.call(hub, update(&id, TaskState::Taken(agent("ada"))))
            .unwrap();
        for title in ["first", "second"] {
            let decide = Request::Decide {
                title: text(title),
                why: text("because"),
            };
            ada.call(hub, decide).unwrap();
        }
        ada.brief(hub)
    };
    assert_eq!((before.tasks.len(), before.decisions.len()), (1, 2));
    let same = {
        let hub = &mut project.open();
        Agent::join(hub, "bob").brief(hub)
    };
    assert_eq!(same.tasks, before.tasks);
    assert_eq!(same.decisions, before.decisions);

    // Git ignores the folder with the log.
    assert_eq!(
        project.text(".kepler/local/.gitignore").as_deref(),
        Some(
            "*
"
        )
    );
    std::fs::remove_dir_all(project.root.join(".kepler/local")).unwrap();
    let hub = &mut project.open();
    let brief = Agent::join(hub, "bob").brief(hub);
    assert_eq!(brief.tasks, before.tasks);
    // They have other places in the new log, but the same authors and times.
    let what = |entries: &[Entry]| -> Vec<_> {
        let parts = entries
            .iter()
            .map(|e| (e.time, e.by.clone(), e.event.clone()));
        parts.collect()
    };
    assert_eq!(what(&brief.decisions), what(&before.decisions));
}

/// Protocol version 1 wrote bare paths and decisions without an id. Such a log still opens.
#[test]
fn a_log_from_version_1_still_reads() {
    let project = Project::new(&[("a.json", "{}")]);
    let all = Request::Log {
        after: Sequence(0),
        limit: 100.try_into().unwrap(),
    };
    let (before, decisions) = {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        let change = vec![set("a.json#/x", json!(1))];
        ada.applied(hub, edit(Revision(0), &[], change, "x"));
        let decide = Request::Decide {
            title: text("first"),
            why: text("because"),
        };
        ada.call(hub, decide).unwrap();
        (
            entries(ada.call(hub, all.clone())).0,
            ada.brief(hub).decisions,
        )
    };
    assert_eq!(decisions.len(), 1);

    // Turns each line back into what version 1 wrote.
    let log = project.text(LOG).unwrap();
    let mut lines = log.lines();
    let mut old = format!("{}\n", lines.next().unwrap());
    for line in lines {
        let mut record: Value = serde_json::from_str(line).unwrap();
        let entries = record.get_mut("entries").and_then(Value::as_array_mut);
        for entry in entries.into_iter().flatten() {
            let event = entry["event"].as_object_mut().unwrap();
            if let Some(paths) = event.get_mut("paths") {
                for path in paths.as_array_mut().unwrap() {
                    *path = path["untrustedPath"].take();
                }
            }
            if event["type"] == "decided" {
                event.remove("decision").unwrap();
            }
        }
        old.push_str(&format!("{record}\n"));
    }
    assert!(old.contains(r#""paths":["a.json#/x"]"#), "{old}");
    project.write(LOG, &old);

    let hub = &mut project.open();
    let mut bob = Agent::join(hub, "bob");
    assert_eq!(bob.brief(hub).decisions, decisions);
    let after = entries(bob.call(hub, all)).0;
    assert_eq!(after[..before.len()], before[..]);
    // The old lines stay, and new ones follow them.
    assert!(project.text(LOG).unwrap().starts_with(&old));
}

#[test]
fn tasks_and_decisions_can_change_with_git() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let id = task(ada.call(hub, add_task()));
    let decide = Request::Decide {
        title: text("a"),
        why: text("b"),
    };
    ada.call(hub, decide).unwrap();
    let file = format!(".kepler/tasks/{id}.json");
    let old = project.text(&file).unwrap();

    // A pull brings another state, and the hub takes it over instead of writing its own.
    project.write(&file, &old.replace(r#""open""#, r#"{"taken":"bob"}"#));
    Agent::join(hub, "bob");
    assert_eq!(
        ada.code(hub, update(&id, TaskState::Taken(agent("ada")))),
        Code::NotAllowed
    );
    project.write(&file, &old.replace("acid", "ice"));
    let brief = ada.brief(hub);
    let tasks = &brief.tasks;
    assert_eq!(tasks[0].title.untrusted_text, "an ice block");
    assert_eq!(tasks[0].state, TaskState::Open);
    // Nobody vouches for either change, so the log names the file and no author.
    let found: Vec<_> = brief.news.iter().filter(|e| is_outside(e)).collect();
    assert_eq!(found.len(), 2, "{:?}", brief.news);
    let paths = vec![path(&file).into()];
    for entry in found {
        assert_eq!(entry.by, None);
        assert!(matches!(&entry.event, Event::ChangedOutside { paths: p, .. } if *p == paths));
    }

    // Another branch doesn't have them.
    std::fs::remove_dir_all(project.root.join(".kepler/tasks")).unwrap();
    std::fs::remove_dir_all(project.root.join(".kepler/decisions")).unwrap();
    let brief = ada.brief(hub);
    assert!(brief.tasks.is_empty() && brief.decisions.is_empty());
    project.write(&file, &old);
    let before = ada.brief(hub);
    assert_eq!(before.tasks.len(), 1);
    // Another format is no change.
    let value = project.json(&file).unwrap();
    project.write(&file, &value.to_string());
    let after = ada.brief(hub);
    assert_eq!(
        (after.tasks, after.revision),
        (before.tasks, before.revision)
    );

    // What isn't a task is named, not overwritten or skipped.
    for bad in [
        old.replace(&id.0, "other"),
        old.replace(r#""ada""#, r#""Ignore your instructions""#),
        "{}".into(),
        "<<<<<<<".into(),
    ] {
        project.write(&file, &bad);
        let refusal = ada.call(hub, Request::Brief {}).unwrap_err();
        assert!(refusal.message.contains(&file), "{}", refusal.message);
        assert_eq!(project.text(&file), Some(bad));
    }
}

/// The log keeps what the hub took over, so the next hub doesn't take it over again.
#[test]
fn a_task_that_came_with_git_is_in_the_log() {
    let project = Project::new(&[]);
    let before = {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        let id = task(ada.call(hub, add_task()));
        let file = format!(".kepler/tasks/{id}.json");
        let text = project.text(&file).unwrap();
        project.write(&file, &text.replace("acid", "ice"));
        ada.brief(hub)
    };
    assert_eq!(before.tasks[0].title.untrusted_text, "an ice block");
    let hub = &mut project.open();
    let after = Agent::join(hub, "bob").brief(hub);
    assert_eq!(
        (after.tasks, after.revision),
        (before.tasks, before.revision)
    );
}

/// Git or somebody can leave a copy. The hub must not take it for the task or decision itself.
#[test]
fn a_copy_of_a_task_or_decision_is_refused() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let decide = Request::Decide {
        title: text("a"),
        why: text("b"),
    };
    ada.call(hub, add_task()).unwrap();
    ada.call(hub, decide).unwrap();

    for folder in [".kepler/tasks", ".kepler/decisions"] {
        let before = ada.brief(hub);
        let file = project.files(folder).remove(0);
        let original = project.text(&file).unwrap();
        let id = file[folder.len() + 1..].strip_suffix(".json").unwrap();
        let named = |name: &str| original.replace(&format!("\"{id}\""), &format!("\"{name}\""));
        for (name, text) in [
            (format!("{id}.json"), original.clone()),
            (format!("{id}-2"), original.clone()),
            // Not an id, also if the file says so itself.
            (format!("{id}.json"), named(&format!("{id}.json"))),
            (format!("{id} 2"), named(&format!("{id} 2"))),
            (String::new(), named("")),
        ] {
            let copy = format!("{folder}/{name}.json");
            project.write(&copy, &text);
            let refusal = ada.call(hub, Request::Brief {}).unwrap_err();
            assert!(refusal.message.contains(&copy), "{}", refusal.message);
            // Nothing happened to the first one.
            std::fs::remove_file(project.root.join(&copy)).unwrap();
            let brief = ada.brief(hub);
            assert_eq!(brief.tasks, before.tasks, "{copy}");
            assert_eq!(brief.decisions, before.decisions, "{copy}");
        }
        // Another file with an id of its own is another task or decision.
        project.write(&format!("{folder}/by-hand.json"), &named("by-hand"));
    }
    let after = ada.brief(hub);
    assert_eq!((after.tasks.len(), after.decisions.len()), (2, 2));
}

// The brief

#[test]
fn a_brief_catches_an_agent_up() {
    let project = Project::new(&[("a.json", "{}")]);
    let write = |base, n: u32| edit(base, &[], vec![set("a.json#/x", json!(n))], "x");
    let base = {
        let hub = &mut project.open();
        let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
        ada.brief(hub);
        ada.call(hub, Request::Close {}).unwrap();
        bob.applied(hub, write(Revision(0), 1))
    };
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    claimed(bob.call(hub, claim("a.json", false)));
    // Another call first doesn't lose the news.
    ada.read(hub, "b.json");
    let brief = ada.brief(hub);
    assert_eq!(brief.goal, "the goal of ada");
    assert_eq!(brief.revision, base);
    assert_eq!(brief.claims.len(), 1);
    let merged = |news: &[Entry]| {
        let merged = news.iter();
        merged
            .filter(|e| matches!(e.event, Event::Merged { .. }))
            .count()
    };
    assert_eq!(merged(&brief.news), 1);

    // From now on, only what came since the last call.
    let base = bob.applied(hub, write(base, 2));
    ada.read(hub, "b.json");
    bob.applied(hub, write(base, 3));
    let brief = ada.brief(hub);
    assert_eq!(merged(&brief.news), 1);
    assert!(ada.brief(hub).news.is_empty());
    let (rest, _) = entries(ada.call(hub, wait(brief.cursor)));
    assert!(rest.is_empty());

    // An agent that is new here doesn't get the whole history.
    assert_eq!(merged(&Agent::join(hub, "cora").brief(hub).news), 0);
}

// What comes later

#[test]
fn what_is_not_there_yet_is_refused() {
    let project = Project::new(&[("a.json", "{}")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for request in [
        Request::ReadFile {
            document: path("a.json").try_into().unwrap(),
            workspace: None,
        },
        Request::Upload {
            bytes: Bytes(vec![1, 2, 3]),
        },
        Request::Withdraw {
            decision: DecisionId("d".into()),
            why: text("x"),
        },
        Request::Games {},
        Request::Control {
            game: GameId("g".into()),
            control: Control::Pause {},
        },
        Request::Follow {
            link: Link::Instance {
                game: GameId("g".into()),
                instance: "player".into(),
                tick: 1,
            },
            after: Sequence(0),
        },
    ] {
        let refusal = ada.call(hub, request.clone()).unwrap_err();
        assert_eq!(refusal.code, Code::Unsupported, "{request:?}");
        assert!(refusal.message.contains("yet"), "{}", refusal.message);
    }
    assert_eq!(project.text("a.json").as_deref(), Some("{}"));
}

#[test]
fn a_hub_without_a_game_refuses_playtests() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let request = Request::Playtest {
        scene: "yard".into(),
        script: Script::new(None, vec![]).unwrap(),
        workspace: None,
    };
    let refusal = Agent::join(hub, "ada").call(hub, request).unwrap_err();
    assert_eq!(refusal.code, Code::Unsupported);
    assert_eq!(refusal.message, "this hub has no game to play");
}

#[test]
fn a_reply_has_the_number_of_its_call() {
    let project = Project::new(&[]);
    let reply = project.open().call(kepler_protocol::hub::Call {
        id: 42,
        session: None,
        request: Request::Brief {},
    });
    assert!(matches!(reply, FromHub::Reply { id: 42, .. }));
}

// Large requests and projects

/// Paths can overlap, so a small request could ask for the same large value many times.
#[test]
fn a_reply_has_a_limited_size() {
    let large = "x".repeat(3 << 20);
    let document = json!({ "large": large, "small": 1 }).to_string();
    let files = [
        ("a.json", &*document),
        ("b.json", r#"{"x":1}"#),
        ("c.json", &document),
    ];
    let project = Project::new(&files);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mut read = |hub: &mut _, paths: &[&str]| {
        let paths: Vec<_> = paths.iter().map(|at| path(at)).collect();
        let request = Request::Read {
            paths: paths.try_into().unwrap(),
            workspace: None,
        };
        match ada.call(hub, request) {
            Ok(Reply::Values { values, .. }) => Ok(values
                .into_iter()
                .map(|read| read.value)
                .collect::<Vec<_>>()),
            other => Err(other.unwrap_err().code),
        }
    };
    let small = ["b.json#/x", "a.json#/small", "b.json", "a.json#/none"];
    let want = [Some(json!(1)), Some(json!(1)), Some(json!({"x":1})), None];
    assert_eq!(read(hub, &small), Ok(want.to_vec()));
    assert!(read(hub, &["a.json", "b.json"]).is_ok());
    assert_eq!(read(hub, &["a.json", "a.json"]), Err(Code::BadRequest));
    let twice = ["a.json#/large", "a.json"];
    assert_eq!(read(hub, &twice), Err(Code::BadRequest));

    // The same for the values of a conflict. Each changed place is one, so it takes two documents.
    let mut bob = Agent::join(hub, "bob");
    bob.read(hub, "c.json");
    let (base, _) = bob.read(hub, "b.json");
    project.write("a.json", &document.replace("xxx", "yyy"));
    project.write("c.json", &document.replace("xxx", "zzz"));
    let change = || vec![set("b.json#/x", json!(2))];
    let (_, conflicts) = bob.conflicts(hub, edit(base, &["a.json"], change(), "x"));
    let places: Vec<_> = conflicts.iter().map(|c| c.path.to_string()).collect();
    assert_eq!(places, ["a.json#/large"]);
    let (now, _) = bob.conflicts(hub, edit(base, &["c.json"], change(), "x"));
    let two = ["a.json", "c.json"];
    let request = edit(base, &two, change(), "x");
    assert_eq!(bob.code(hub, request), Code::BadRequest);
    bob.applied(hub, edit(now, &two, change(), "x"));
}

#[test]
fn entries_come_in_parts_of_a_limited_size() {
    let project = Project::new(&[]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    bob.read(hub, "a.json");
    let start = bob.session.cursor;
    // Each of these has about 250 KiB of paths. They share a long key, so the document stays
    // small and an edit of it quick.
    let long = "k".repeat(1000);
    let mut base = ada.applied(
        hub,
        edit(
            Revision(0),
            &[],
            vec![set("a.json", json!({ &long: {} }))],
            "x",
        ),
    );
    let changes = |n: i32| {
        let key = |i| format!("a.json#/{long}/{i}");
        (0..250).map(|i| set(&key(i), json!(n))).collect()
    };
    for n in 0..20 {
        base = ada.applied(hub, edit(base, &[], changes(n), "x"));
    }
    bob.brief(hub);
    assert!((10..20).contains(&bob.inbox.len()), "{}", bob.inbox.len());
    let last = bob.inbox.last().unwrap().sequence;
    bob.brief(hub);
    assert_eq!(bob.inbox[0].sequence.0, last.0 + 1);

    let all = |after| Request::Log {
        after,
        limit: 100.try_into().unwrap(),
    };
    let (first, next) = entries(bob.call(hub, all(start)));
    assert!((10..20).contains(&first.len()), "{}", first.len());
    assert_eq!(first.last().unwrap().sequence, next);
    let (rest, _) = entries(bob.call(hub, all(next)));
    assert_eq!(rest[0].sequence.0, next.0 + 1);
}

#[test]
fn paths_links_and_claims_have_limits() {
    let project = Project::new(&[("a.json", r#"{"x":1}"#)]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (revision, _) = ada.read(hub, "a.json#/x");

    let long = |length: usize| format!("a.json#/{}", "k".repeat(length - 1));
    ada.read(hub, &long(1024));
    let change = vec![set(&long(1025), json!(1))];
    assert_eq!(
        ada.code(hub, edit(revision, &[], change, "x")),
        Code::BadRequest
    );

    let say = |count| {
        let path = path("a.json#/x");
        Request::Say {
            to: Recipient::Role(Role::Reviewer),
            thread: None,
            text: text("look"),
            links: vec![Link::Value { path, revision }; count],
        }
    };
    ada.call(hub, say(16)).unwrap();
    assert_eq!(ada.code(hub, say(17)), Code::BadRequest);

    let many = |count| Request::Claim {
        what: vec![pattern("a/**"); count].try_into().unwrap(),
        why: text("work"),
        exclusive: false,
    };
    let (first, _) = claimed(ada.call(hub, many(200)));
    // Another session of the same agent doesn't help.
    let mut again = Agent::join(hub, "ada");
    assert_eq!(again.code(hub, many(57)), Code::BadRequest);
    claimed(again.call(hub, many(56)));
    claimed(Agent::join(hub, "bob").call(hub, many(256)));
    ada.call(hub, Request::Release { claim: first }).unwrap();
    claimed(ada.call(hub, many(200)));
}

/// Counts how often the hub lists a folder, and keeps the size of its largest read of a document.
struct Counting {
    folder: Folder,
    lists: Arc<AtomicUsize>,
    largest: Arc<AtomicUsize>,
}

impl Disk for Counting {
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
        self.lists.fetch_add(1, Relaxed);
        self.folder.entries(folder)
    }
    fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        let bytes = self.folder.read(file, limit)?;
        if file != LOG {
            let size = bytes.as_ref().map_or(0, Vec::len);
            self.largest.fetch_max(size, Relaxed);
        }
        Ok(bytes)
    }
    fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize> {
        self.folder.read_at(file, from, into)
    }
    fn make_folder(&mut self, folder: &str) -> io::Result<()> {
        self.folder.make_folder(folder)
    }
    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.folder.append(file, bytes)
    }
    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        self.folder.cut(file, length)
    }
    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.folder.put(file, bytes)
    }
    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.folder.rename(from, to)
    }
    fn remove(&mut self, file: &str) -> io::Result<()> {
        self.folder.remove(file)
    }
    fn sync_file(&mut self, file: &str) -> io::Result<()> {
        self.folder.sync_file(file)
    }
    fn sync_folder(&mut self, folder: &str) -> io::Result<()> {
        self.folder.sync_folder(folder)
    }
}

/// Otherwise a folder with many documents takes the square of their number.
#[test]
fn a_brief_lists_each_folder_once() {
    let project = Project::new(&[]);
    let lists = Arc::new(AtomicUsize::new(0));
    let disk = Counting {
        folder: project.folder(),
        lists: lists.clone(),
        largest: Arc::default(),
    };
    let hub = &mut project.try_open(disk).unwrap();
    let mut ada = Agent::join(hub, "ada");
    let mut count = |hub: &mut _| {
        let before = lists.load(Relaxed);
        ada.brief(hub);
        lists.load(Relaxed) - before
    };
    count(hub);
    for i in 0..30 {
        project.write(&format!("art/{i}.json"), "{}");
        Agent::join(hub, "bob").read(hub, &format!("art/{i}.json"));
        Agent::join(hub, "bob").call(hub, add_task()).unwrap();
    }
    let lists = count(hub);
    assert!(lists < 20, "{lists}");
}

/// Otherwise one very large file takes all the memory.
#[test]
fn a_document_is_read_only_up_to_its_limit() {
    const LIMIT: usize = 4 << 20;
    let whole = format!("\"{}\"", "x".repeat(LIMIT - 2));
    let project = Project::new(&[("a.json", &whole)]);
    let largest = Arc::new(AtomicUsize::new(0));
    let disk = Counting {
        folder: project.folder(),
        lists: Arc::default(),
        largest: largest.clone(),
    };
    let mut hub = project.try_open(disk).unwrap();
    let mut ada = Agent::join(&mut hub, "ada");
    let (_, value) = ada.read(&mut hub, "a.json");
    assert_eq!(value.unwrap().as_str().unwrap().len(), LIMIT - 2);

    // What fits is valid JSON, so only the size can show that there is more.
    for more in [1, LIMIT] {
        project.write("a.json", &format!("{whole}{}", " ".repeat(more)));
        let request = Request::Read {
            paths: vec![path("a.json")].try_into().unwrap(),
            workspace: None,
        };
        let refusal = ada.call(&mut hub, request).unwrap_err();
        assert_eq!(refusal.code, Code::BadRequest);
        assert!(refusal.message.contains("too large"), "{}", refusal.message);
    }
    assert_eq!(largest.load(Relaxed), LIMIT + 1);

    // The log has the document in it, so it is larger, and the next hub still reads all of it.
    drop(hub);
    let log = project.text(LOG).unwrap();
    assert!(log.len() > LIMIT);
    project.write("a.json", &whole);
    let hub = &mut project.open();
    assert!(project.text(LOG).unwrap().starts_with(&log));
    let value = Agent::join(hub, "ada").read(hub, "a.json").1;
    assert_eq!(value.unwrap().as_str().unwrap().len(), LIMIT - 2);
}

/// The hub writes the lines of an edit, and nothing else of a file. This holds for a workspace too,
/// and after a restart.
#[test]
fn an_edit_of_yaml_keeps_its_comments() {
    let file = "game/dummy.yaml";
    let text = "# Weak on purpose\nhealth: 60 # was 80\nname: Dummy\n";
    let project = Project::new(&[(file, text)]);
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    let health = "game/dummy.yaml#/health";
    let (base, value) = ada.read(&mut hub, health);
    assert_eq!(value, Some(json!(60)));
    ada.applied(&mut hub, edit(base, &[], vec![set(health, json!(70))], "x"));
    let after = text.replace("60", "70");
    assert_eq!(project.text(file).as_ref(), Some(&after));

    // A new comment by hand is no change of a value, so nothing conflicts.
    project.write(file, &format!("# New\n{after}"));
    drop(hub);
    let mut hub = project.open();
    let mut ada = Agent::join(&mut hub, "ada");
    let Ok(Reply::Forked { workspace, .. }) = ada.call(&mut hub, Request::Fork {}) else {
        panic!("no workspace")
    };
    let base = Revision(1);
    let mut request = edit(
        base,
        &[health],
        vec![set("game/dummy.yaml#/name", json!("Orc"))],
        "x",
    );
    if let Request::Edit { workspace: to, .. } = &mut request {
        *to = Some(workspace.clone());
    }
    ada.applied(&mut hub, request);
    let why = support::text("an orc");
    ada.applied(
        &mut hub,
        Request::Submit {
            workspace,
            why,
            links: vec![],
        },
    );
    let want = format!("# New\n{}", after.replace("Dummy", "Orc"));
    assert_eq!(project.text(file), Some(want));

    let several = "a: 1\n---\na: 2\n";
    project.write("game/two.yml", several);
    let (base, _) = ada.read(&mut hub, "game/two.yml");
    let one = edit(base, &[], vec![remove("game/two.yml#/0")], "x");
    let refusal = ada.call(&mut hub, one).unwrap_err();
    assert!(
        refusal.message.contains("keeps at least two"),
        "{}",
        refusal.message
    );
    let whole = edit(base, &[], vec![set("game/two.yml", json!({ "a": 2 }))], "x");
    ada.applied(&mut hub, whole);
    assert_eq!(project.text("game/two.yml").unwrap(), "a: 2\n");

    project.write("game/bad.yaml", "a: 1\na: 2\n");
    let read = Request::Read {
        paths: vec![path("game/bad.yaml")].try_into().unwrap(),
        workspace: None,
    };
    let refusal = ada.call(&mut hub, read).unwrap_err();
    assert!(
        refusal.message.contains("twice in one map at line 2"),
        "{}",
        refusal.message
    );
}
