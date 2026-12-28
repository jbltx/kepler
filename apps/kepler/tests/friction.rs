//! The tasks of the first demo again, where agents ran into refusals (#236): see the scenes, look up
//! the fields of a box region, settle a conflict without typing values again, and name the steps of a
//! playtest.

mod support;

use serde_json::{Value, json};
use support::{
    Project,
    mcp::{Client, revision},
};

const SCENE: &str = "entities/arena_scene.yaml";
const GOBLIN: &str = "entities/arena_scene.yaml#/placements/2/position";
const REGIONS: &str = "entities/arena_scene.yaml#/regions/-";
const LAVA: &str = "playtests/walk-into-lava.json";

fn set(path: &str, value: impl Into<Value>) -> Value {
    json!({ "do": "set", "path": path, "value": value.into() })
}

fn edit(base: u64, changes: Value) -> Value {
    json!({ "base": base, "changes": changes, "why": "a try" })
}

#[test]
fn the_tasks_of_the_first_demo_need_no_guess() {
    let project = Project::arena();
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    let mut bob = Client::started(&project, "bob");

    let scenes = bob.ok("scenes", json!({}));
    assert!(
        scenes.contains(r#""Arena" in "entities/arena_scene.yaml""#),
        "{scenes}"
    );
    assert!(
        scenes.contains(r#"The project's playtests play "Arena""#),
        "{scenes}"
    );
    let fields = bob.ok("fields", json!({ "kind": "Scene", "at": "regions" }));
    assert!(
        fields.contains("halfExtents: a list of 3 number"),
        "{fields}"
    );

    for agent in [&mut ada, &mut bob] {
        agent.ok("workspace", json!({ "do": "fork" }));
    }
    let base = revision(&ada.ok("read", json!({ "paths": [GOBLIN] })));
    ada.ok("edit", edit(base, json!([set(GOBLIN, json!([-4, 0, 7]))])));
    let pit = json!({
        "name": "BoxPit", "shape": "Box", "origin": [20, 0, 20], "halfExtents": [1, 1, 1],
        "grantedTags": ["Zone.Hazard.Fire"],
    });
    let insert = json!({ "do": "insert", "path": REGIONS, "value": pit });
    bob.ok(
        "edit",
        edit(base, json!([set(GOBLIN, json!([-4, 0, 5])), insert])),
    );

    ada.ok(
        "workspace",
        json!({ "do": "submit", "why": "goblin further back" }),
    );
    let conflict = bob.fails("workspace", json!({ "do": "submit", "why": "a box pit" }));
    let now = revision(&conflict);
    assert!(
        conflict.contains(&format!("call `settle` with base {now}")),
        "{conflict}"
    );
    let free = json!({ "base": now, "paths": [{ "path": LAVA, "take": "mine" }] });
    let refused = bob.fails("settle", free);
    assert!(refused.contains("has no conflict to settle"), "{refused}");
    let take = json!({ "base": now, "paths": [{ "path": GOBLIN, "take": "theirs" }] });
    let settled = bob.ok("settle", take);
    assert!(settled.contains("settled in your workspace"), "{settled}");
    bob.ok("workspace", json!({ "do": "submit", "why": "a box pit" }));
    let scene = project.text(SCENE);
    assert!(
        scene.contains("BoxPit") && scene.contains("[-4, 0, 7]"),
        "{scene}"
    );

    // Names in a playtest, and in an edit of one.
    let named = json!({ "scene": "Arena", "steps": [
        { "name": "walk", "set": { "Key.S": 1 } },
        { "name": "in", "advance": 1.6 },
        { "name": "burnt", "expect": "player-1", "tags": ["State.Debuff.Burning"] },
    ] });
    let played = bob.ok("playtest", named);
    assert!(played.starts_with("passed"), "{played}");
    bob.ok("workspace", json!({ "do": "fork" }));
    let base = revision(&bob.ok("read", json!({ "paths": [LAVA] })));
    let name = set(&format!("{LAVA}#/steps/9/name"), "entered");
    bob.ok("edit", edit(base, json!([name])));
    let health = format!("{LAVA}#/steps/entered/attributes/Health");
    bob.ok("edit", edit(base, json!([set(&health, 95)])));
    let wrong = format!("{LAVA}#/steps/exited/attributes/Health");
    let unknown = bob.fails("edit", edit(base, json!([set(&wrong, 95)])));
    assert!(unknown.contains(r#"is named "exited""#), "{unknown}");
    bob.ok(
        "workspace",
        json!({ "do": "submit", "why": "a name for a step" }),
    );
    let lava = project.json(LAVA);
    assert_eq!(lava["steps"][9]["name"], "entered");

    // What a tool refuses.
    let outside = json!({ "base": 1, "paths": [{ "path": GOBLIN, "take": "mine" }] });
    assert!(
        bob.fails("settle", outside)
            .contains("you are in no workspace")
    );
    let kind = bob.fails("fields", json!({ "kind": "Box" }));
    assert!(kind.contains("there is no kind `Box`"), "{kind}");
    let step = json!({ "scene": "Arena", "steps": [{ "name": "7", "advance": 1 }] });
    assert!(bob.fails("playtest", step).contains("isn't a number"));
}
