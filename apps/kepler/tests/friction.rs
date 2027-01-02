//! The tasks of the first demo again, where agents ran into refusals (#236): see the scenes, look up
//! the fields of a box region, settle a conflict without typing values again, and name the steps of a
//! playtest.

mod support;

use serde_json::{Value, json};
use support::{
    Project,
    mcp::{Client, revision},
};

const SCENE: &str = "entities/field.yaml";
const THING: &str = "entities/field.yaml#/2/placements/1/position";
const FIRST: &str = "entities/field.yaml#/2/placements/0/position";
const PUSH: &str = support::STILL_PLAYTEST;

fn set(path: &str, value: impl Into<Value>) -> Value {
    json!({ "do": "set", "path": path, "value": value.into() })
}

fn edit(base: u64, changes: Value) -> Value {
    json!({ "base": base, "changes": changes, "why": "a try" })
}

#[test]
fn the_tasks_of_the_first_demo_need_no_guess() {
    let project = Project::still();
    let _hub = project.serve();
    let mut ada = Client::started(&project, "ada");
    let mut bob = Client::started(&project, "bob");

    let scenes = bob.ok("scenes", json!({}));
    assert!(
        scenes.contains(r#""Field" in "entities/field.yaml""#),
        "{scenes}"
    );
    assert!(
        scenes.contains(r#"The project's playtests play "Field""#),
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
    let base = revision(&ada.ok("read", json!({ "paths": [THING] })));
    ada.ok("edit", edit(base, json!([set(THING, json!([-4, 0, 7]))])));
    let moved = set(FIRST, json!([1, 0, 1]));
    bob.ok(
        "edit",
        edit(base, json!([set(THING, json!([-4, 0, 5])), moved])),
    );

    ada.ok(
        "workspace",
        json!({ "do": "submit", "why": "a thing further back" }),
    );
    let conflict = bob.fails(
        "workspace",
        json!({ "do": "submit", "why": "the first thing moves" }),
    );
    let now = revision(&conflict);
    assert!(
        conflict.contains(&format!("call `settle` with base {now}")),
        "{conflict}"
    );
    let free = json!({ "base": now, "paths": [{ "path": PUSH, "take": "mine" }] });
    let refused = bob.fails("settle", free);
    assert!(refused.contains("has no conflict to settle"), "{refused}");
    let take = json!({ "base": now, "paths": [{ "path": THING, "take": "theirs" }] });
    let settled = bob.ok("settle", take);
    assert!(settled.contains("settled in your workspace"), "{settled}");
    bob.ok(
        "workspace",
        json!({ "do": "submit", "why": "the first thing moves" }),
    );
    let scene = project.text(SCENE);
    assert!(
        scene.contains("[1, 0, 1]") && scene.contains("[-4, 0, 7]"),
        "{scene}"
    );

    // Names in a playtest, and in an edit of one.
    let named = json!({ "scene": "Field", "steps": [
        { "name": "push", "set": { "Push": 1 } },
        { "name": "wait", "advance": 1.6 },
        { "name": "still", "expect": "thing-2", "tags": ["State.Still"] },
    ] });
    let played = bob.ok("playtest", named);
    assert!(played.starts_with("passed"), "{played}");
    bob.ok("workspace", json!({ "do": "fork" }));
    let base = revision(&bob.ok("read", json!({ "paths": [PUSH] })));
    let name = set(&format!("{PUSH}#/steps/2/name"), "checked");
    bob.ok("edit", edit(base, json!([name])));
    let speed = format!("{PUSH}#/steps/checked/attributes/Speed");
    bob.ok("edit", edit(base, json!([set(&speed, 1)])));
    let wrong = format!("{PUSH}#/steps/pushed/attributes/Speed");
    let unknown = bob.fails("edit", edit(base, json!([set(&wrong, 1)])));
    assert!(unknown.contains(r#"is named "pushed""#), "{unknown}");
    bob.ok(
        "workspace",
        json!({ "do": "submit", "why": "a name for a step" }),
    );
    let push = project.json(PUSH);
    assert_eq!(push["steps"][2]["name"], "checked");

    // What a tool refuses.
    let outside = json!({ "base": 1, "paths": [{ "path": THING, "take": "mine" }] });
    assert!(
        bob.fails("settle", outside)
            .contains("you are in no workspace")
    );
    let kind = bob.fails("fields", json!({ "kind": "Box" }));
    assert!(kind.contains("there is no kind `Box`"), "{kind}");
    let step = json!({ "scene": "Field", "steps": [{ "name": "7", "advance": 1 }] });
    assert!(bob.fails("playtest", step).contains("isn't a number"));
}
