//! Conflicts are on the paths that an edit read and wrote, not on whole documents.

mod support;

use kepler_hub::Hub;
use kepler_protocol::{
    NonEmpty, Revision, WorkspaceId,
    edit::Conflict,
    hub::{Code, Reply, Request, Settled, Take},
};
use serde_json::json;
use support::{Agent, Project, edit, insert, path, set, text};

const SCENE: &str = "scene.json";
const NAME: &str = "scene.json#/name";
const ABILITIES: &str = "scene.json#/controller/abilities";
const REGIONS: &str = "scene.json#/regions";

fn arena() -> Project {
    let scene = r#"{ "name": "arena", "controller": { "abilities": [] }, "regions": [] }"#;
    Project::new(&[(SCENE, scene)])
}

fn fork(hub: &mut Hub, agent: &mut Agent) -> WorkspaceId {
    match agent.call(hub, Request::Fork {}) {
        Ok(Reply::Forked { workspace, .. }) => workspace,
        other => panic!("{other:?}"),
    }
}

fn within(name: &WorkspaceId, mut request: Request) -> Request {
    if let Request::Edit { workspace, .. } = &mut request {
        *workspace = Some(name.clone());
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

fn settle(name: &WorkspaceId, base: Revision, at: &str, take: Take) -> Request {
    Request::Settle {
        workspace: name.clone(),
        base,
        paths: NonEmpty::new(vec![Settled {
            path: path(at),
            take,
        }])
        .unwrap(),
    }
}

fn places(conflicts: &[Conflict]) -> Vec<String> {
    conflicts.iter().map(|c| c.path.to_string()).collect()
}

/// `fire` and `lava` both change the scene, each its own part of it.
fn fire(base: Revision, reads: &[&str]) -> Request {
    let fireball = json!({ "abilityClass": "FireballAbility" });
    edit(
        base,
        reads,
        vec![insert(&format!("{ABILITIES}/-"), fireball)],
        "fireball",
    )
}

fn lava(base: Revision, reads: &[&str]) -> Request {
    let pit = json!({ "name": "LavaPit" });
    edit(
        base,
        reads,
        vec![insert(&format!("{REGIONS}/-"), pit)],
        "lava",
    )
}

#[test]
fn two_agents_change_different_paths_of_one_document_and_both_merge() {
    let project = arena();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let (hers, his) = (fork(hub, &mut ada), fork(hub, &mut bob));
    let zero = Revision(0);
    ada.applied(hub, within(&hers, fire(zero, &[NAME])));
    bob.applied(hub, within(&his, lava(zero, &[NAME])));
    ada.applied(hub, submit(&hers));
    bob.applied(hub, submit(&his));
    let scene = project.json(SCENE).unwrap();
    assert_eq!(
        scene["controller"]["abilities"].as_array().unwrap().len(),
        1
    );
    assert_eq!(scene["regions"].as_array().unwrap().len(), 1);

    // The same without workspaces.
    let now = ada.read(hub, NAME).0;
    ada.applied(hub, fire(now, &[NAME]));
    bob.applied(hub, lava(now, &[NAME]));
}

#[test]
fn the_same_path_still_conflicts() {
    let project = arena();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    bob.applied(hub, within(&his, lava(zero, &[])));
    ada.applied(hub, lava(zero, &[]));
    let (_, conflicts) = bob.conflicts(hub, submit(&his));
    assert_eq!(places(&conflicts), [REGIONS]);
    // A read counts as much as a write.
    let (_, conflicts) = bob.conflicts(hub, fire(zero, &[REGIONS]));
    assert_eq!(places(&conflicts), [REGIONS]);
}

/// The conflict is at the smaller of the two paths: that is what changed, or what was read.
#[test]
fn a_parent_and_its_child_conflict() {
    let project = arena();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let zero = Revision(0);
    let one = ada.applied(hub, lava(zero, &[]));

    // A read of the parent, and a change below it.
    let (_, conflicts) = bob.conflicts(hub, fire(zero, &["scene.json#/regions"]));
    assert_eq!(places(&conflicts), [REGIONS]);
    let radius = "scene.json#/regions/0/radius";
    ada.applied(hub, edit(one, &[], vec![set(radius, json!(4))], "bigger"));
    let (_, conflicts) = bob.conflicts(hub, fire(one, &[REGIONS]));
    assert_eq!(places(&conflicts), [radius]);

    // A read of the child, and a change of its parent.
    let (_, conflicts) = bob.conflicts(hub, fire(zero, &["scene.json#/regions/0"]));
    assert_eq!(places(&conflicts), ["scene.json#/regions/0"]);
}

/// A read of a whole document still meets any change in it, but only where that change is.
#[test]
fn a_whole_document_read_conflicts_where_it_changed() {
    let project = arena();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let zero = Revision(0);
    ada.applied(hub, lava(zero, &[]));
    let (now, conflicts) = bob.conflicts(hub, fire(zero, &[SCENE]));
    assert_eq!(places(&conflicts), [REGIONS]);
    assert_eq!(conflicts[0].now, Some(json!([{ "name": "LavaPit" }])));
    bob.applied(hub, fire(now, &[SCENE]));
}

/// Demo 1: `fire` read the whole scene to add a block, and `lava` added a region meanwhile.
#[test]
fn a_region_of_another_agent_leaves_the_block_alone() {
    let project = arena();
    let hub = &mut project.open();
    // Ada is `fire` and Bob is `lava`.
    let (mut fire_agent, mut lava_agent) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let zero = Revision(0);

    // What only rests on the controller merges.
    let block = fork(hub, &mut fire_agent);
    let reads = ["scene.json#/controller"];
    fire_agent.applied(hub, within(&block, fire(zero, &reads)));
    lava_agent.applied(hub, lava(zero, &[]));
    fire_agent.applied(hub, submit(&block));

    // What read all of it conflicts at the region only, and taking theirs there keeps the block.
    let block = fork(hub, &mut fire_agent);
    let base = fire_agent.read(hub, SCENE).0;
    fire_agent.applied(hub, within(&block, fire(base, &[SCENE])));
    lava_agent.applied(hub, lava(base, &[]));
    let (now, conflicts) = fire_agent.conflicts(hub, submit(&block));
    assert_eq!(places(&conflicts), [REGIONS]);
    fire_agent.applied(hub, settle(&block, now, REGIONS, Take::Theirs));
    fire_agent.applied(hub, submit(&block));
    let scene = project.json(SCENE).unwrap();
    assert_eq!(
        scene["controller"]["abilities"].as_array().unwrap().len(),
        2
    );
    assert_eq!(scene["regions"].as_array().unwrap().len(), 2);
}

/// Theirs at the whole document would drop the block, and leave a step with nothing in it.
#[test]
fn a_settle_never_leaves_an_empty_workspace() {
    let project = arena();
    let hub = &mut project.open();
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    bob.applied(hub, within(&his, fire(zero, &[SCENE])));
    ada.applied(hub, lava(zero, &[]));
    let (now, _) = bob.conflicts(hub, submit(&his));
    let refusal = bob
        .call(hub, settle(&his, now, SCENE, Take::Theirs))
        .unwrap_err();
    assert_eq!(refusal.code, Code::BadRequest);
    assert!(
        refusal.message.contains("no changes"),
        "{}",
        refusal.message
    );
    assert!(refusal.message.contains(REGIONS), "{}", refusal.message);
    // Nothing happened, so the conflict is there still.
    let (_, conflicts) = bob.conflicts(hub, submit(&his));
    assert_eq!(places(&conflicts), [REGIONS]);
}

const CONTROLLER: &str = "scene.json#/controller";

/// Bob replaces the controller, and Ada changes the abilities in it meanwhile.
fn replaced_controller(hub: &mut Hub) -> (Agent, WorkspaceId, Revision) {
    let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let his = fork(hub, &mut bob);
    let zero = Revision(0);
    let controller = json!({ "abilities": ["dash"], "speed": 2 });
    let changes = vec![set(CONTROLLER, controller)];
    bob.applied(hub, within(&his, edit(zero, &[], changes, "faster")));
    bob.applied(hub, within(&his, lava(zero, &[])));
    let abilities = vec![set(ABILITIES, json!(["jump"]))];
    ada.applied(hub, edit(zero, &[], abilities, "jump"));
    let (now, conflicts) = bob.conflicts(hub, submit(&his));
    // The whole write, not only the part that Ada changed.
    assert_eq!(places(&conflicts), [CONTROLLER]);
    let refusal = bob
        .call(hub, settle(&his, now, ABILITIES, Take::Mine))
        .unwrap_err();
    assert!(refusal.message.contains(CONTROLLER), "{}", refusal.message);
    (bob, his, now)
}

#[test]
fn mine_at_a_replaced_parent_keeps_the_write() {
    let project = arena();
    let hub = &mut project.open();
    let (mut bob, his, now) = replaced_controller(hub);
    bob.applied(hub, settle(&his, now, CONTROLLER, Take::Mine));
    bob.applied(hub, submit(&his));
    let scene = project.json(SCENE).unwrap();
    assert_eq!(
        scene["controller"],
        json!({ "abilities": ["dash"], "speed": 2 })
    );
    assert_eq!(scene["regions"].as_array().unwrap().len(), 1);
}

#[test]
fn theirs_at_a_replaced_parent_drops_the_whole_write() {
    let project = arena();
    let hub = &mut project.open();
    let (mut bob, his, now) = replaced_controller(hub);
    bob.applied(hub, settle(&his, now, CONTROLLER, Take::Theirs));
    bob.applied(hub, submit(&his));
    let scene = project.json(SCENE).unwrap();
    assert_eq!(scene["controller"], json!({ "abilities": ["jump"] }));
    assert_eq!(scene["regions"].as_array().unwrap().len(), 1);
}
