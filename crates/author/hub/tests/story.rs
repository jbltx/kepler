//! Two agents change one game at the same time, and settle it between them.

mod support;

use kepler_protocol::{
    Revision, Sequence,
    hub::{Event, Link, Recipient, Reply, Request},
};
use serde_json::json;
use support::{Agent, Project, agent, changed_by, edit, path, pattern, set, text};

const BURN: &str = "effects/burn.json";

/// Ada makes the fire tick faster while Bob makes each tick stronger. Alone, both are fine.
/// Together, fire would hurt four times as much.
#[test]
fn two_agents_conflict_and_settle_it() {
    let project = Project::new(&[(BURN, r#"{ "period": 1.0, "damage": 5 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));

    // Both look at the same state.
    let (seen_by_ada, _) = ada.read(hub, BURN);
    let (seen_by_bob, _) = bob.read(hub, BURN);
    assert_eq!(seen_by_ada, seen_by_bob);

    // Ada is first.
    let faster = edit(
        seen_by_ada,
        &["effects/burn.json#/damage"],
        vec![set("effects/burn.json#/period", json!(0.5))],
        "fire feels slow",
    );
    let first = ada.applied(hub, faster);

    // Bob's edit depends on the period that he read. He gets the new one, and who changed it.
    let stronger = |base| {
        edit(
            base,
            &["effects/burn.json#/period"],
            vec![set("effects/burn.json#/damage", json!(10))],
            "fire is too weak",
        )
    };
    let (now, conflicts) = bob.conflicts(hub, stronger(seen_by_bob));
    assert_eq!(now, first);
    assert_eq!(conflicts.len(), 1, "nobody changed the damage");
    let conflict = &conflicts[0];
    assert_eq!(conflict.path, path("effects/burn.json#/period"));
    assert_eq!(conflict.now, Some(json!(0.5)));
    assert_eq!(conflict.revision, first);
    assert_eq!(
        changed_by(conflict),
        (agent("ada"), "fire feels slow".into())
    );
    // Nothing of it was applied. His inbox tells the same story.
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 0.5, "damage": 5 }))
    );
    assert!(matches!(bob.heard()[..], [Event::Merged { revision, .. }] if *revision == first));

    // He asks whoever works on it, and points at the evidence.
    let question = Request::Say {
        to: Recipient::Documents(pattern("effects/**")),
        thread: None,
        text: text("Your period doubles the damage. Can I take 6 instead of 10?"),
        links: vec![Link::Value {
            path: path("effects/burn.json#/period"),
            revision: first,
        }],
    };
    let Ok(Reply::Said { thread }) = bob.call(hub, question) else {
        panic!()
    };

    // Ada hears it with her next call, whatever that is. She follows the link and answers.
    ada.read(hub, "scenes/arena.json");
    let (link, message) = match ada.heard()[..] {
        [Event::Said { links, message, .. }] => (links[0].clone(), message),
        ref other => panic!("{other:?}"),
    };
    assert!(message.untrusted_text.starts_with("Your period"));
    assert_eq!(ada.inbox[0].by.as_ref().unwrap().agent, agent("bob"));
    let Ok(Reply::Values { values, .. }) = ada.call(
        hub,
        Request::Follow {
            link,
            after: Sequence(0),
        },
    ) else {
        panic!()
    };
    assert_eq!(values[0].value, Some(json!(0.5)));
    let answer = Request::Say {
        to: Recipient::Agent(agent("bob")),
        thread: Some(thread.clone()),
        text: text("Yes, 6 is fine."),
        links: vec![],
    };
    assert_eq!(ada.call(hub, answer), Ok(Reply::Said { thread }));

    // Bob decides again, from what he knows now.
    let settled = edit(
        now,
        &["effects/burn.json#/period"],
        vec![set("effects/burn.json#/damage", json!(6))],
        "a bit stronger, agreed with ada",
    );
    let second = bob.applied(hub, settled);
    assert!(matches!(bob.heard()[..], [Event::Said { .. }]));
    assert!(second > first);
    let both = json!({ "period": 0.5, "damage": 6 });
    assert_eq!(project.json(BURN), Some(both.clone()));

    // Now Ada is the one who is behind.
    let (_, conflicts) = ada.conflicts(
        hub,
        edit(
            first,
            &[],
            vec![set("effects/burn.json#/damage", json!(4))],
            "too strong with this period",
        ),
    );
    assert_eq!(
        changed_by(&conflicts[0]),
        (agent("bob"), "a bit stronger, agreed with ada".into())
    );
    assert_eq!(conflicts[0].now, Some(json!(6)));
    assert!(matches!(ada.heard()[..], [Event::Merged { revision, .. }] if *revision == second));
    assert_eq!(project.json(BURN), Some(both));
}

/// The other half: edits that don't touch each other both go in, from the same base.
#[test]
fn an_edit_moves_on_top_of_others() {
    let project = Project::new(&[
        (BURN, r#"{ "period": 1.0, "damage": 5 }"#),
        ("scenes/arena.json", r#"{ "blocks": ["floor"] }"#),
    ]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (base, _) = ada.read(hub, BURN);
    bob.read(hub, "scenes/arena.json");

    let same_file = |field: &str| {
        let at = format!("{BURN}#/{field}");
        edit(base, &[&at], vec![set(&at, json!(2))], "tuning")
    };
    ada.applied(hub, same_file("period"));
    bob.applied(hub, same_file("damage"));
    let lava = vec![support::insert(
        "scenes/arena.json#/blocks/-",
        json!("lava"),
    )];
    let last = bob.applied(
        hub,
        edit(base, &["scenes/arena.json"], lava, "a lava block"),
    );

    assert_eq!(last, Revision(base.0 + 3));
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 2, "damage": 2 }))
    );
    assert_eq!(
        project.json("scenes/arena.json"),
        Some(json!({ "blocks": ["floor", "lava"] }))
    );
}
