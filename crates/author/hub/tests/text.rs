//! Agents read and write text files, such as `README.md`, as they do documents.

mod support;

use kepler_protocol::{
    Document, Revision, WorkspaceId,
    edit::{Change, ChangedBy, Outcome},
    hub::{Code, Event, Refusal, Reply, Request},
};
use serde_json::json;
use support::{Agent, Project, edit, path, remove, set, text};

fn doc(at: &str) -> Document {
    path(at).try_into().unwrap()
}

fn set_text(at: &str, text: &str) -> Change {
    Change::SetText {
        path: doc(at),
        text: text.into(),
    }
}

fn read_text(at: &str, workspace: Option<&WorkspaceId>) -> Request {
    Request::ReadText {
        document: doc(at),
        workspace: workspace.cloned(),
    }
}

fn text_of(answer: Result<Reply, Refusal>) -> (Revision, Option<String>) {
    match answer {
        Ok(Reply::Text { revision, text }) => (revision, text),
        other => panic!("{other:?}"),
    }
}

#[test]
fn an_agent_reads_and_writes_a_text_file() {
    let project = Project::new(&[("README.md", "# Arena\r\n\nIt burns. \u{e9}\n")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let (base, now) = text_of(ada.call(hub, read_text("README.md", None)));
    assert_eq!(now.as_deref(), Some("# Arena\r\n\nIt burns. \u{e9}\n"));
    // Case doesn't count, as for documents.
    let (_, same) = text_of(ada.call(hub, read_text("readme.MD", None)));
    assert_eq!(same, now);
    assert_eq!(text_of(ada.call(hub, read_text("none.md", None))).1, None);

    let kb = "# Fire\n\nWhat an agent must know.\n";
    let write = vec![
        set_text("README.md", "# Arena\n"),
        set_text("blocks/fire/KB.md", kb),
        set_text("notes.txt", ""),
    ];
    let revision = ada.applied(hub, edit(base, &[], write, "write the docs"));
    assert_eq!(project.text("README.md").as_deref(), Some("# Arena\n"));
    assert_eq!(project.text("blocks/fire/KB.md").as_deref(), Some(kb));
    assert_eq!(project.text("notes.txt").as_deref(), Some(""));
    let (at, now) = text_of(ada.call(hub, read_text("blocks/fire/KB.md", None)));
    assert_eq!((at, now.as_deref()), (revision, Some(kb)));
    // `read` sees the whole text as one string.
    assert_eq!(ada.read(hub, "README.md").1, Some(json!("# Arena\n")));

    let gone = edit(revision, &[], vec![remove("notes.txt")], "not needed");
    ada.applied(hub, gone);
    assert_eq!(project.text("notes.txt"), None);
}

#[test]
fn a_text_file_conflicts_and_goes_into_the_log() {
    let project = Project::new(&[("KB.md", "old\n")]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, _) = text_of(ada.call(hub, read_text("KB.md", None)));
    text_of(bob.call(hub, read_text("KB.md", None)));
    let mine = edit(base, &[], vec![set_text("KB.md", "ada\n")], "hers");
    let revision = ada.applied(hub, mine);
    // Bob read it, so he hears of it.
    let merged = bob.call(hub, read_text("KB.md", None));
    assert_eq!(text_of(merged).1.as_deref(), Some("ada\n"));

    let theirs = edit(base, &[], vec![set_text("KB.md", "bob\n")], "his");
    let (now, conflicts) = bob.conflicts(hub, theirs);
    assert_eq!(now, revision);
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].path, path("KB.md"));
    assert_eq!(conflicts[0].now, Some(json!("ada\n")));
    assert!(matches!(conflicts[0].by, ChangedBy::Agent { .. }));
    assert_eq!(project.text("KB.md").as_deref(), Some("ada\n"));

    // Changed without the hub: the log says so, with the path.
    project.write("KB.md", "by hand\n");
    let (later, now) = text_of(ada.call(hub, read_text("KB.md", None)));
    assert_eq!(now.as_deref(), Some("by hand\n"));
    assert_eq!(later.0, revision.0 + 1);
    let Ok(Reply::Entries { entries, .. }) = ada.call(
        hub,
        Request::Log {
            after: kepler_protocol::Sequence(0),
            limit: 100.try_into().unwrap(),
        },
    ) else {
        panic!()
    };
    let paths = |event: &Event| match event {
        Event::Merged { paths, .. } | Event::ChangedOutside { paths, .. } => {
            paths.iter().map(|p| p.untrusted_path.to_string()).collect()
        }
        _ => vec![],
    };
    let logged: Vec<Vec<String>> = entries.iter().map(|e| paths(&e.event)).collect();
    let logged: Vec<_> = logged.into_iter().filter(|p| !p.is_empty()).collect();
    assert_eq!(
        logged,
        [vec!["KB.md".to_string()], vec!["KB.md".to_string()]]
    );
    assert!(
        entries
            .iter()
            .any(|e| matches!(e.event, Event::Conflicted { .. }))
    );
}

#[test]
fn a_workspace_holds_text_until_it_is_submitted() {
    let project = Project::new(&[("README.md", "old\n")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let Ok(Reply::Forked {
        workspace,
        revision,
    }) = ada.call(hub, Request::Fork {})
    else {
        panic!()
    };
    let write = edit(
        revision,
        &[],
        vec![set_text("README.md", "new\n"), set_text("KB.md", "kb\n")],
        "docs",
    );
    let Request::Edit { edit: write, .. } = write else {
        panic!()
    };
    let inside = Request::Edit {
        edit: write,
        workspace: Some(workspace.clone()),
    };
    ada.applied(hub, inside);
    let mine = text_of(ada.call(hub, read_text("README.md", Some(&workspace))));
    assert_eq!(mine.1.as_deref(), Some("new\n"));
    let others = text_of(ada.call(hub, read_text("README.md", None)));
    assert_eq!(others.1.as_deref(), Some("old\n"));
    assert_eq!(project.text("KB.md"), None);

    let submit = Request::Submit {
        workspace,
        why: text("docs"),
        links: vec![],
    };
    assert!(matches!(ada.edit(hub, submit), Outcome::Applied { .. }));
    assert_eq!(project.text("README.md").as_deref(), Some("new\n"));
    assert_eq!(project.text("KB.md").as_deref(), Some("kb\n"));
}

#[test]
fn what_is_not_a_text_file_is_refused() {
    let big = "x".repeat((256 << 10) + 1);
    let project = Project::new(&[
        ("a.json", "{}"),
        ("big.md", &big),
        ("latin1.md", ""),
        ("art.png", "png"),
    ]);
    std::fs::write(project.root.join("latin1.md"), [b'a', 0xe9]).unwrap();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for (at, want) in [
        ("a.json", Code::BadRequest),
        ("art.png", Code::NotAllowed),
        ("README", Code::NotAllowed),
        (".kepler/notes.md", Code::NotAllowed),
        (".KEPLER/notes.md", Code::NotAllowed),
        ("big.md", Code::BadRequest),
        ("latin1.md", Code::BadRequest),
    ] {
        assert_eq!(ada.code(hub, read_text(at, None)), want, "{at}");
    }
    // A pointer or `..` never parses as a document.
    for bad in ["a.md#/x", "../a.md", "a/../b.md"] {
        let request = serde_json::json!({ "type": "readText", "document": bad, "workspace": null });
        assert!(serde_json::from_value::<Request>(request).is_err(), "{bad}");
    }

    let start = project.text("a.json");
    for (bad, want) in [
        (set_text("a.json", "{}"), Code::BadRequest),
        (set_text("art.png", "x"), Code::NotAllowed),
        (set_text(".kepler/a.md", "x"), Code::NotAllowed),
        (set_text(".Kepler/a.md", "x"), Code::NotAllowed),
        (set_text("a.md", &big), Code::BadRequest),
        (set("a.md", json!("x")), Code::BadRequest),
        (set("big.md#/x", json!(1)), Code::BadRequest),
        (remove("big.md#/x"), Code::BadRequest),
        // A text file can't be a folder of another one.
        (set_text("a.json/b.md", "x"), Code::BadRequest),
    ] {
        let what = format!("{:.100}", format!("{bad:?}"));
        // The first change is fine. It must not stay.
        let changes = vec![set("a.json#/n", json!(1)), bad];
        let code = ada.code(hub, edit(Revision(0), &[], changes, "x"));
        assert_eq!(code, want, "{what}");
    }
    assert_eq!(project.text("a.json"), start);
    assert_eq!(project.text("a.md"), None);
    assert_eq!(
        project
            .files(".kepler")
            .iter()
            .filter(|f| f.ends_with(".md"))
            .count(),
        0
    );

    // `eve` may only write `effects/**`.
    let mut eve = Agent::join(hub, "eve");
    let other = edit(Revision(0), &[], vec![set_text("KB.md", "x")], "x");
    assert_eq!(eve.code(hub, other), Code::NotAllowed);
}

#[cfg(unix)]
#[test]
fn no_link_leads_to_a_text_file() {
    use std::os::unix::fs::symlink;

    let elsewhere = Project::new(&[("secret.md", "key\n")]);
    let project = Project::new(&[("real/a.md", "a\n")]);
    symlink(&elsewhere.root, project.root.join("folder")).unwrap();
    symlink(
        elsewhere.root.join("secret.md"),
        project.root.join("file.md"),
    )
    .unwrap();
    symlink(project.root.join("real"), project.root.join("inside")).unwrap();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    for at in [
        "folder/secret.md",
        "folder/new.md",
        "file.md",
        "inside/a.md",
    ] {
        assert_eq!(ada.code(hub, read_text(at, None)), Code::BadRequest, "{at}");
        let write = edit(Revision(0), &[], vec![set_text(at, "x")], "x");
        assert_eq!(ada.code(hub, write), Code::BadRequest, "{at}");
    }
    assert_eq!(elsewhere.text("secret.md").as_deref(), Some("key\n"));
    assert_eq!(elsewhere.files(".").len(), 1);
}
