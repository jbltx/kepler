//! "Take theirs" and "keep mine": a workspace settles its conflicts path by path, without typing a
//! value again.

mod support;

use kepler_hub::Hub;
use kepler_protocol::{
    NonEmpty, Revision, WorkspaceId,
    edit::Outcome,
    hub::{Code, Refusal, Reply, Request, Settled, Take},
};
use serde_json::{Value, json};
use support::{Agent, LOG, Project, edit, path, remove, set, text};

const BURN: &str = "effects/burn.json";
const PERIOD: &str = "effects/burn.json#/period";
const DAMAGE: &str = "effects/burn.json#/damage";

fn burn() -> Project {
    Project::new(&[(BURN, r#"{ "period": 1.0, "damage": 5 }"#)])
}

fn fork(hub: &mut Hub, agent: &mut Agent) -> WorkspaceId {
    match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    }
}

fn within(name: &WorkspaceId, mut request: Request) -> Request {
    match &mut request {
        Request::Edit { workspace, .. } | Request::Read { workspace, .. } => {
            *workspace = Some(name.clone());
        }
        other => panic!("{other:?}"),
    }
    request
}

fn submit(name: &WorkspaceId) -> Request {
    Request::Submit {
        workspace: name.clone(),
        why: text("x"),
        links: vec![],
    }
}

fn settle(name: &WorkspaceId, base: Revision, paths: &[(&str, Take)]) -> Request {
    let paths = paths.iter().map(|(at, take)| Settled {
        path: path(at),
        take: *take,
    });
    Request::Settle {
        workspace: name.clone(),
        base,
        paths: NonEmpty::new(paths.collect()).unwrap(),
    }
}

fn look(hub: &mut Hub, agent: &mut Agent, name: &WorkspaceId, at: &str) -> Option<Value> {
    let read = Request::Read {
        paths: vec![path(at)].try_into().unwrap(),
        workspace: Some(name.clone()),
    };
    match agent.call(hub, read) {
        Ok(Reply::Values { mut values, .. }) => values.remove(0).value,
        other => panic!("{other:?}"),
    }
}

fn refusal(answer: Result<Reply, Refusal>) -> Refusal {
    answer.unwrap_err()
}

/// Ada merged a faster and stronger fire. Bob made his own, and keeps only his damage.
#[test]
fn theirs_at_one_path_and_mine_at_another() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    let mine = vec![set(PERIOD, json!(2.0)), set(DAMAGE, json!(10))];
    bob.applied(hub, within(&his, edit(zero, &[], mine, "slower")));
    let hers = vec![set(PERIOD, json!(0.5)), set(DAMAGE, json!(7))];
    ada.applied(hub, edit(zero, &[], hers, "faster"));
    let (now, conflicts) = bob.conflicts(hub, submit(&his));
    assert_eq!(conflicts.len(), 2);

    let take = settle(&his, now, &[(PERIOD, Take::Theirs), (DAMAGE, Take::Mine)]);
    assert_eq!(bob.applied(hub, take), now);
    assert_eq!(look(hub, &mut bob, &his, PERIOD), Some(json!(0.5)));
    assert_eq!(look(hub, &mut bob, &his, DAMAGE), Some(json!(10)));
    bob.applied(hub, submit(&his));
    let want = json!({ "period": 0.5, "damage": 10 });
    assert_eq!(project.json(BURN), Some(want));
    // The log says it in the hub's words.
    let log = project.text(LOG).unwrap();
    let settled = format!("settled: kept mine at {DAMAGE}; took theirs at {PERIOD}");
    assert!(log.contains(&settled), "{log}");
}

/// Mine at a value that the workspace removed removes it. Mine where it only read writes nothing.
#[test]
fn mine_keeps_what_the_workspace_did_there() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    let gone = edit(zero, &[PERIOD], vec![remove(DAMAGE)], "no damage");
    bob.applied(hub, within(&his, gone));
    let hers = vec![set(PERIOD, json!(0.5)), set(DAMAGE, json!(7))];
    ada.applied(hub, edit(zero, &[], hers, "faster"));
    let (now, _) = bob.conflicts(hub, submit(&his));

    let take = settle(&his, now, &[(BURN, Take::Mine)]);
    bob.applied(hub, take);
    bob.applied(hub, submit(&his));
    assert_eq!(project.json(BURN), Some(json!({ "period": 0.5 })));
}

/// Theirs at a whole document also drops what nobody else changed in it.
#[test]
fn theirs_at_a_document_drops_all_of_it() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    let mine = edit(zero, &[BURN], vec![set(DAMAGE, json!(10))], "y");
    bob.applied(hub, within(&his, mine));
    let ice = edit(zero, &[], vec![set("effects/ice.json", json!({}))], "ice");
    bob.applied(hub, within(&his, ice));
    ada.applied(hub, edit(zero, &[], vec![set(PERIOD, json!(0.5))], "x"));
    let (now, _) = bob.conflicts(hub, submit(&his));

    bob.applied(hub, settle(&his, now, &[(BURN, Take::Theirs)]));
    assert_eq!(look(hub, &mut bob, &his, DAMAGE), Some(json!(5)));
    bob.applied(hub, submit(&his));
    assert_eq!(
        project.json(BURN),
        Some(json!({ "period": 0.5, "damage": 5 }))
    );
    assert_eq!(project.json("effects/ice.json"), Some(json!({})));
}

#[test]
fn what_can_not_be_settled() {
    let project = burn();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    let mine = vec![set(PERIOD, json!(2.0)), set(DAMAGE, json!(10))];
    bob.applied(hub, within(&his, edit(zero, &[], mine, "slower")));

    // Nothing to settle yet.
    let early = refusal(bob.call(hub, settle(&his, zero, &[(PERIOD, Take::Mine)])));
    assert_eq!(early.code, Code::BadRequest);
    assert!(
        early.message.ends_with("this workspace has none"),
        "{}",
        early.message
    );

    let hers = vec![set(PERIOD, json!(0.5)), set(DAMAGE, json!(7))];
    let now = ada.applied(hub, edit(zero, &[], hers, "faster"));
    let free = refusal(bob.call(hub, settle(&his, now, &[("effects/ice.json", Take::Mine)])));
    assert_eq!(free.code, Code::BadRequest);
    assert!(
        free.message.contains("The conflicts are at"),
        "{}",
        free.message
    );

    let twice = settle(&his, now, &[(PERIOD, Take::Mine), (BURN, Take::Theirs)]);
    assert!(refusal(bob.call(hub, twice)).message.contains("overlaps"));
    let ahead = settle(&his, Revision(now.0 + 1), &[(PERIOD, Take::Mine)]);
    assert_eq!(refusal(bob.call(hub, ahead)).code, Code::BadRequest);
    let private = settle(&his, now, &[(".kepler/hub.json", Take::Mine)]);
    assert_eq!(refusal(bob.call(hub, private)).code, Code::NotAllowed);
    let nobody = settle(&WorkspaceId("w".into()), now, &[(PERIOD, Take::Mine)]);
    assert_eq!(refusal(ada.call(hub, nobody)).code, Code::NotFound);
    // Not his.
    let hers = settle(&his, now, &[(PERIOD, Take::Mine)]);
    assert_eq!(refusal(ada.call(hub, hers)).code, Code::NotFound);

    // Half of them, or from before the newest change: a conflict still, and nothing changes.
    let half = settle(&his, now, &[(PERIOD, Take::Theirs)]);
    let Outcome::Conflict { conflicts, .. } = bob.edit(hub, half) else {
        panic!("it isn't a conflict");
    };
    assert_eq!(conflicts.len(), 1);
    assert_eq!(conflicts[0].path, path(DAMAGE));
    let late = ada.applied(hub, edit(now, &[], vec![set(PERIOD, json!(0.25))], "z"));
    let old = settle(&his, now, &[(PERIOD, Take::Theirs), (DAMAGE, Take::Mine)]);
    assert!(matches!(bob.edit(hub, old), Outcome::Conflict { .. }));
    assert_eq!(look(hub, &mut bob, &his, PERIOD), Some(json!(2.0)));

    // A reviewer can't.
    let mut rev = Agent::join(hub, "rev");
    let all = settle(&his, late, &[(BURN, Take::Mine)]);
    assert_eq!(refusal(rev.call(hub, all)).code, Code::NotAllowed);
}
