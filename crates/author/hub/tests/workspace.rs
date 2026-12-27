//! An agent tries edits in a fork, gets what others did, and merges it as one.

mod support;

use kepler_protocol::{
    Revision, WorkspaceId,
    edit::{Change, ChangedBy, Conflict, Outcome},
    hub::{Code, Event, Refusal, Reply, Request},
};
use serde_json::{Value, json};
use support::{
    Agent, LEASE, LOG, Project, changed_by, edit, insert, path, pattern, remove, set, text,
};

const BURN: &str = "effects/burn.json";
const PERIOD: &str = "effects/burn.json#/period";
const DAMAGE: &str = "effects/burn.json#/damage";
const WEEK: u64 = 7 * 24 * 60 * 60;

fn burn() -> Project {
    Project::new(&[(BURN, r#"{ "period": 1.0, "damage": 5 }"#)])
}

fn fork(hub: &mut kepler_hub::Hub, agent: &mut Agent) -> WorkspaceId {
    match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    }
}

/// The same request in a workspace.
fn within(name: &WorkspaceId, mut request: Request) -> Request {
    match &mut request {
        Request::Edit { workspace, .. }
        | Request::Read { workspace, .. }
        | Request::List { workspace, .. } => *workspace = Some(name.clone()),
        other => panic!("{other:?}"),
    }
    request
}

fn submit(name: &WorkspaceId, why: &str) -> Request {
    Request::Submit {
        workspace: name.clone(),
        why: text(why),
    }
}

fn discard(name: &WorkspaceId) -> Request {
    Request::Discard {
        workspace: name.clone(),
    }
}

fn read(at: &str) -> Request {
    Request::Read {
        paths: vec![path(at)].try_into().unwrap(),
        workspace: None,
    }
}

fn look(
    hub: &mut kepler_hub::Hub,
    agent: &mut Agent,
    name: &WorkspaceId,
    at: &str,
) -> (Revision, Option<Value>) {
    match agent.call(hub, within(name, read(at))) {
        Ok(Reply::Values {
            revision,
            mut values,
        }) => (revision, values.remove(0).value),
        other => panic!("{other:?}"),
    }
}

fn paths(conflicts: &[Conflict]) -> Vec<String> {
    conflicts.iter().map(|c| c.path.to_string()).collect()
}

fn gone(answer: Result<Reply, Refusal>) -> bool {
    answer.is_err_and(|refusal| refusal.code == Code::NotFound)
}

/// Both work alone, and both change the fire. The second one hears of it when it submits, and
/// settles it in its workspace.
#[test]
fn two_workspaces_conflict_and_both_merge() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (hers, his) = (fork(hub, &mut ada), fork(hub, &mut bob));
    let base = look(hub, &mut ada, &hers, BURN).0;

    let faster = edit(base, &[DAMAGE], vec![set(PERIOD, json!(0.5))], "faster");
    ada.applied(hub, within(&hers, faster));
    let stronger = edit(base, &[PERIOD], vec![set(DAMAGE, json!(10))], "stronger");
    bob.applied(hub, within(&his, stronger));
    let ice = edit(base, &[], vec![set("effects/ice.json", json!({}))], "ice");
    bob.applied(hub, within(&his, ice));

    // Each sees its own fork, and nobody else does.
    assert_eq!(look(hub, &mut ada, &hers, PERIOD).1, Some(json!(0.5)));
    assert_eq!(look(hub, &mut ada, &hers, DAMAGE).1, Some(json!(5)));
    assert_eq!(look(hub, &mut bob, &his, PERIOD).1, Some(json!(1.0)));
    assert_eq!(look(hub, &mut bob, &his, DAMAGE).1, Some(json!(10)));
    assert_eq!(
        bob.read(hub, BURN).1,
        Some(json!({ "period": 1.0, "damage": 5 }))
    );
    assert!(ada.inbox.is_empty() && bob.inbox.is_empty());

    let first = ada.applied(hub, submit(&hers, "fire feels slow"));
    assert_eq!(first, Revision(base.0 + 1));
    assert!(gone(ada.call(hub, submit(&hers, "again"))));

    // Nothing of his is merged, not even what nobody else touched.
    let (now, conflicts) = bob.conflicts(hub, submit(&his, "a hot fire"));
    assert_eq!((now, paths(&conflicts)), (first, vec![PERIOD.to_string()]));
    assert_eq!(conflicts[0].now, Some(json!(0.5)));
    assert_eq!(changed_by(&conflicts[0]).1, "fire feels slow");
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 0.5, "damage": 5 }))
    );
    assert_eq!(project.json("effects/ice.json"), None);
    // He asks again without an answer to it.
    bob.conflicts(hub, submit(&his, "a hot fire"));
    // His fork still is what it was.
    assert_eq!(
        look(hub, &mut bob, &his, BURN),
        (base, Some(json!({ "period": 1.0, "damage": 10 })))
    );

    let settled = edit(now, &[PERIOD], vec![set(DAMAGE, json!(6))], "less");
    bob.applied(hub, within(&his, settled));
    assert_eq!(
        look(hub, &mut bob, &his, BURN),
        (now, Some(json!({ "period": 0.5, "damage": 6 })))
    );
    let second = bob.applied(hub, submit(&his, "a hot fire"));
    // Two edits and one answer to a conflict are one revision.
    assert_eq!(second, Revision(first.0 + 1));
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 0.5, "damage": 6 }))
    );
    assert_eq!(project.json("effects/ice.json"), Some(json!({})));

    ada.brief(hub);
    let merged = |event: &&Event| matches!(event, Event::Merged { why, .. } if why.untrusted_text == "a hot fire");
    assert_eq!(ada.heard().into_iter().filter(merged).count(), 1);
}

#[test]
fn a_workspace_follows_the_project_until_they_conflict() {
    let project = Project::new(&[("a.json", r#"{ "x": 1, "y": 1, "z": 1 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mine = fork(hub, &mut ada);
    let one = |base, at: &str, n: i32| edit(base, &[], vec![set(at, json!(n))], "x");
    ada.applied(hub, within(&mine, one(Revision(0), "a.json#/x", 2)));

    let now = bob.applied(hub, one(Revision(0), "a.json#/y", 3));
    let want = json!({ "x": 2, "y": 3, "z": 1 });
    assert_eq!(look(hub, &mut ada, &mine, "a.json"), (now, Some(want)));

    // It stays whole where it is. A mix of both would be a state that nobody made.
    bob.applied(
        hub,
        edit(
            now,
            &[],
            vec![set("a.json#/x", json!(9)), set("a.json#/z", json!(9))],
            "x",
        ),
    );
    let want = json!({ "x": 2, "y": 3, "z": 1 });
    assert_eq!(look(hub, &mut ada, &mine, "a.json"), (now, Some(want)));
    // An edit elsewhere needs an answer to it too.
    let elsewhere = within(&mine, one(now, "b.json", 1));
    let (_, conflicts) = ada.conflicts(hub, elsewhere);
    assert_eq!(paths(&conflicts), ["a.json#/x"]);
}

/// What the agent changed at that place before is replaced. Otherwise an `insert` came twice.
#[test]
fn settling_a_conflict_replaces_what_was_there() {
    let project = Project::new(&[("a.json", r#"{ "list": ["old"], "box": {}, "n": 1 }"#)]);
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mine = fork(hub, &mut ada);
    let change = |base, changes| edit(base, &[], changes, "x");
    let add = |what: &str| insert("a.json#/list/-", json!(what));
    let zero = Revision(0);
    let before = vec![
        add("ada"),
        set("a.json#/box/a", json!(1)),
        set("a.json#/n", json!(2)),
    ];
    ada.applied(hub, within(&mine, change(zero, before)));
    let theirs = vec![add("bob"), remove("a.json#/box")];
    let now = bob.applied(hub, change(zero, theirs));

    // One answer isn't enough for two conflicts.
    let half = within(&mine, change(now, vec![add("ada")]));
    let (_, conflicts) = ada.conflicts(hub, half);
    assert_eq!(paths(&conflicts), ["a.json#/box/a"]);
    // She lets go of the box. The other change of hers stays.
    let both = edit(now, &["a.json#/box/a"], vec![add("ada")], "both");
    ada.applied(hub, within(&mine, both));
    let want = json!({ "list": ["old", "bob", "ada"], "n": 2 });
    assert_eq!(look(hub, &mut ada, &mine, "a.json").1, Some(want.clone()));
    ada.applied(hub, submit(&mine, "x"));
    assert_eq!(project.json("a.json"), Some(want));
}

#[test]
fn a_change_without_the_hub_conflicts_with_a_workspace() {
    let project = burn();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mine = fork(hub, &mut ada);
    let slower = |base| edit(base, &[], vec![set(PERIOD, json!(2))], "slower");
    ada.applied(hub, within(&mine, slower(Revision(0))));
    project.write(BURN, r#"{ "period": 7, "damage": 5 }"#);
    let (now, conflicts) = ada.conflicts(hub, submit(&mine, "x"));
    assert_eq!(
        (&conflicts[0].by, &conflicts[0].now),
        (&ChangedBy::Outside, &Some(json!(7)))
    );
    ada.applied(hub, within(&mine, slower(now)));
    ada.applied(hub, submit(&mine, "x"));
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 2, "damage": 5 }))
    );
}

#[test]
fn a_workspace_outlives_its_session_and_the_hub() {
    let project = burn();
    let (mine, stuck, now) = {
        let hub = &mut project.open();
        let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
        let (mine, stuck) = (fork(hub, &mut ada), fork(hub, &mut ada));
        let change = |at, n| edit(Revision(0), &[], vec![set(at, json!(n))], "x");
        ada.applied(hub, within(&mine, change(DAMAGE, 6)));
        ada.applied(hub, within(&stuck, change(PERIOD, 6)));
        let now = bob.applied(hub, change(PERIOD, 2));
        let settle = edit(now, &[], vec![set(PERIOD, json!(4))], "x");
        ada.applied(hub, within(&stuck, settle));
        (mine, stuck, now)
    };
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let want = json!({ "period": 2, "damage": 6 });
    assert_eq!(look(hub, &mut ada, &mine, BURN), (now, Some(want)));
    let want = json!({ "period": 4, "damage": 5 });
    assert_eq!(look(hub, &mut ada, &stuck, BURN), (now, Some(want)));

    // Its new session still hears what matters to it.
    let mut ada = Agent::join(hub, "ada");
    bob.applied(hub, edit(now, &[], vec![set(DAMAGE, json!(1))], "x"));
    ada.read(hub, "b.json");
    assert!(matches!(ada.heard()[..], [Event::Merged { .. }]));

    // It outlives the lease too, and ends a week after its last edit.
    project.clock.pass(u64::from(LEASE));
    let mut ada = Agent::join(hub, "ada");
    ada.conflicts(hub, submit(&mine, "x"));
    ada.applied(hub, submit(&stuck, "x"));
    project.clock.pass(WEEK);
    let mut ada = Agent::join(hub, "ada");
    assert!(gone(ada.call(hub, submit(&mine, "x"))));
}

#[test]
fn a_workspace_ends_when_it_is_discarded() {
    let project = burn();
    let mine = {
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        let mine = fork(hub, &mut ada);
        // Without changes, there is nothing to merge.
        assert_eq!(ada.code(hub, submit(&mine, "x")), Code::BadRequest);
        let gone = edit(Revision(0), &[], vec![remove(BURN)], "x");
        ada.applied(hub, within(&mine, gone));
        assert_eq!(look(hub, &mut ada, &mine, BURN).1, None);
        assert_eq!(ada.call(hub, discard(&mine)), Ok(Reply::Done));
        mine
    };
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let list = Request::List {
        documents: pattern("**"),
        workspace: None,
    };
    let change = edit(Revision(0), &[], vec![set(PERIOD, json!(1))], "x");
    for request in [
        discard(&mine),
        submit(&mine, "x"),
        within(&mine, read(BURN)),
        within(&mine, list),
        within(&mine, change),
    ] {
        assert!(gone(ada.call(hub, request)));
    }
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 1.0, "damage": 5 }))
    );
}

#[test]
fn a_workspace_belongs_to_its_agent() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let mine = fork(hub, &mut ada);
    let change = edit(Revision(0), &[], vec![set(PERIOD, json!(1))], "x");
    for request in [
        discard(&mine),
        submit(&mine, "x"),
        within(&mine, read(BURN)),
        within(&mine, change),
    ] {
        assert!(gone(bob.call(hub, request)));
    }
    ada.applied(
        hub,
        within(
            &mine,
            edit(Revision(0), &[], vec![set(PERIOD, json!(2))], "x"),
        ),
    );
    let mut reviewer = Agent::join(hub, "rev");
    assert_eq!(reviewer.code(hub, Request::Fork {}), Code::NotAllowed);
}

/// A fork is no way around the rules of the project.
#[test]
fn permissions_and_claims_hold_in_a_workspace() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut eve) = (Agent::join(hub, "ada"), Agent::join(hub, "eve"));
    let mine = fork(hub, &mut eve);
    let change = |at| edit(Revision(0), &[], vec![set(at, json!({}))], "x");
    let secret = within(&mine, change("scenes/a.json"));
    assert_eq!(eve.code(hub, secret), Code::NotAllowed);
    let hidden = within(&mine, change(".kepler/hub.json"));
    assert_eq!(eve.code(hub, hidden), Code::NotAllowed);

    eve.applied(hub, within(&mine, change("effects/ice.json")));
    let claim = Request::Claim {
        what: vec![pattern("effects/**")].try_into().unwrap(),
        why: text("mine"),
        exclusive: true,
    };
    ada.call(hub, claim).unwrap();
    assert_eq!(eve.code(hub, submit(&mine, "x")), Code::Claimed);
    assert_eq!(project.json("effects/ice.json"), None);
    ada.call(hub, Request::Close {}).unwrap();
    eve.applied(hub, submit(&mine, "x"));
}

#[test]
fn a_bad_edit_leaves_the_workspace_as_it_was() {
    let project = burn();
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mine = fork(hub, &mut ada);
    let good = edit(Revision(0), &[], vec![set("a.json", json!([1]))], "x");
    ada.applied(hub, within(&mine, good));
    for (changes, why) in [
        (
            vec![set("a.json#/0", json!(2)), set("a.json#/7", json!(2))],
            "changes[1]",
        ),
        (vec![remove("nothing.json")], "changes[0]"),
        (vec![set("a.json/b.json", json!(1))], "folder"),
    ] {
        let bad = within(&mine, edit(Revision(0), &[], changes, "x"));
        let refusal = ada.call(hub, bad).unwrap_err();
        assert_eq!(refusal.code, Code::BadRequest);
        assert!(refusal.message.contains(why), "{}", refusal.message);
    }
    assert_eq!(look(hub, &mut ada, &mine, "a.json").1, Some(json!([1])));
}

#[test]
fn a_list_has_what_the_workspace_made_and_removed() {
    let project = Project::new(&[("a.json", "1"), ("b.json", "1"), ("c.json", "1")]);
    let hub = &mut project.open();
    let mut ada = Agent::join(hub, "ada");
    let mine = fork(hub, &mut ada);
    let changes = vec![
        remove("a.json"),
        set("B.json", json!(2)),
        set("d.json", json!(1)),
        set("e.txt.json", json!(1)),
        remove("e.txt.json"),
        set("deep/f.json", json!(1)),
    ];
    ada.applied(hub, within(&mine, edit(Revision(0), &[], changes, "x")));
    let list = Request::List {
        documents: pattern("*"),
        workspace: None,
    };
    let mut names = |request| match ada.call(hub, request) {
        Ok(Reply::Documents { documents, .. }) => {
            let names = documents.iter().map(|path| path.to_string().to_lowercase());
            names.collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    };
    assert_eq!(
        names(within(&mine, list.clone())),
        ["b.json", "c.json", "d.json"]
    );
    assert_eq!(names(list), ["a.json", "b.json", "c.json"]);
}

#[test]
fn workspaces_are_limited_in_number_and_size() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let all: Vec<_> = (0..4).map(|_| fork(hub, &mut ada)).collect();
    let refusal = ada.call(hub, Request::Fork {}).unwrap_err();
    // An agent that lost the id gets it here.
    assert!(refusal.message.contains(&all[0].0), "{}", refusal.message);
    fork(hub, &mut bob);
    ada.call(hub, discard(&all[0])).unwrap();
    let mine = fork(hub, &mut ada);

    let mut full = |changes: Vec<Change>| {
        let bytes = |hub: &mut _, ada: &mut Agent| look(hub, ada, &mine, "n.json").1;
        for i in 0.. {
            let request = within(&mine, edit(Revision(0), &[], changes.clone(), "x"));
            let before = bytes(hub, &mut ada);
            if let Err(refusal) = ada.call(hub, request) {
                assert_eq!(refusal.code, Code::BadRequest);
                assert!(refusal.message.contains("Submit it"), "{}", refusal.message);
                assert_eq!(bytes(hub, &mut ada), before);
                return i;
            }
        }
        unreachable!()
    };
    // Three values of a MiB fit, and then four times 256 small ones don't.
    assert_eq!(full(vec![set("n.json", json!("x".repeat(1 << 20)))]), 3);
    assert_eq!(full(vec![set("n.json", json!(1)); 256]), 3);
    ada.applied(hub, submit(&mine, "it still merges"));
    assert_eq!(project.json("n.json"), Some(json!(1)));
}

/// The log keeps each version of a document whole. A workspace adds one, however many edits it had.
#[test]
fn edits_in_a_workspace_cost_little_log() {
    const EDITS: u64 = 100;
    let large = json!({ "text": "x".repeat(100_000), "n": 0 }).to_string();
    let grown = |inside: bool| {
        let project = Project::new(&[("a.json", &large)]);
        let size = || project.text(LOG).unwrap().len();
        let hub = &mut project.open();
        let mut ada = Agent::join(hub, "ada");
        let base = ada.read(hub, "a.json").0;
        let before = size();
        let change = |base, n| edit(base, &[], vec![set("a.json#/n", json!(n))], "tuning");
        if inside {
            let mine = fork(hub, &mut ada);
            for n in 1..=EDITS {
                ada.applied(hub, within(&mine, change(base, n)));
            }
            let Outcome::Applied { .. } = ada.edit(hub, submit(&mine, "tuned")) else {
                panic!()
            };
        } else {
            (1..=EDITS).fold(base, |base, n| ada.applied(hub, change(base, n)));
        }
        assert_eq!(project.json("a.json").unwrap()["n"], EDITS);
        size() - before
    };
    let (inside, direct) = (grown(true), grown(false));
    println!("{EDITS} edits: {inside} bytes in a workspace, {direct} without");
    assert!(inside < 150_000, "{inside}");
    assert!(direct > 50 * inside, "{direct}");
}
