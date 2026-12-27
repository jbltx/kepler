//! Two agents change one game at the same time and settle it, with nothing but the commands.
//!
//! The hub's own `story.rs` checks the details of the answers.

mod support;

use serde_json::json;
use support::{Project, events};

const BURN: &str = "effects/burn.json";

#[test]
fn two_agents_conflict_and_settle_it() {
    let project = Project::new(&[(BURN, json!({ "period": 1.0, "damage": 5 }))]);
    let _hub = project.serve();
    let (ada, bob) = (project.agent("ada"), project.agent("bob"));

    // Both look at the same state.
    let base = ada.ok(&["read", BURN])["reply"]["revision"].clone();
    assert_eq!(bob.ok(&["read", BURN])["reply"]["revision"], base);

    // Ada claims the effects and makes fire tick faster.
    let claim = json!({
        "type": "claim", "what": ["effects/**"], "why": "tuning fire", "exclusive": false
    });
    assert_eq!(ada.send("call", &claim).0, 0);
    let faster = json!({
        "base": base, "reads": ["effects/burn.json#/damage"], "why": "fire feels slow",
        "changes": [{ "do": "set", "path": "effects/burn.json#/period", "value": 0.5 }],
    });
    let (code, first) = ada.send("edit", &faster);
    assert_eq!(
        (code, &first["reply"]["outcome"]["result"]),
        (0, &json!("applied"))
    );
    let first = first["reply"]["outcome"]["revision"].clone();
    // Her harness will wake her.
    let ada_waits = ada.wait();

    // Bob makes each tick stronger, from the period that he read. That one is old.
    let stronger = |base, damage, why| {
        json!({
            "base": base, "reads": ["effects/burn.json#/period"], "why": why,
            "changes": [{ "do": "set", "path": "effects/burn.json#/damage", "value": damage }],
        })
    };
    let (code, answer) = bob.send("edit", &stronger(&base, 10, "fire is too weak"));
    assert_eq!(code, 6);
    let conflict = &answer["reply"]["outcome"]["conflicts"][0];
    assert_eq!(conflict["now"], 0.5);
    assert_eq!(conflict["by"]["agent"], "ada");
    assert_eq!(
        conflict["by"]["why"],
        json!({ "untrustedText": "fire feels slow" })
    );
    assert_eq!(events(&answer["inbox"]), ["claimed", "merged"]);
    assert_eq!(project.json(BURN), json!({ "period": 0.5, "damage": 5 }));

    // He asks whoever works there, and shows what he means.
    let link = format!("effects/burn.json#/period@{first}");
    let question = "Your period doubles the damage. Can I take 6 instead of 10?";
    bob.ok(&["say", "--to", "docs:effects/**", "--link", &link, question]);
    let bob_waits = bob.wait();

    // That wakes Ada. She looks at the evidence and answers.
    let (code, news) = ada_waits.end();
    assert_eq!(code, 0);
    let said = &news["reply"]["entries"][0];
    assert_eq!(said["by"]["agent"], "bob");
    assert_eq!(
        said["event"]["message"],
        json!({ "untrustedText": question })
    );
    let follow = json!({ "type": "follow", "link": said["event"]["links"][0] });
    let (_, evidence) = ada.send("call", &follow);
    assert_eq!(evidence["reply"]["values"][0]["value"], 0.5);
    let thread = said["event"]["thread"].as_str().unwrap();
    ada.ok(&[
        "say",
        "--to",
        "agent:bob",
        "--thread",
        thread,
        "Yes, 6 is fine.",
    ]);
    let ada_waits = ada.wait();

    // That wakes Bob, and he decides again.
    let (code, news) = bob_waits.end();
    assert_eq!((code, events(&news["reply"]["entries"])), (0, vec!["said"]));
    let (code, _) = bob.send("edit", &stronger(&first, 6, "agreed with ada"));
    assert_eq!(code, 0);
    assert_eq!(project.json(BURN), json!({ "period": 0.5, "damage": 6 }));

    // Ada hears about the merge, because she claims the effects.
    let (code, news) = ada_waits.end();
    assert_eq!(
        (code, events(&news["reply"]["entries"])),
        (0, vec!["merged"])
    );
    for agent in [ada, bob] {
        agent.ok(&["close"]);
        assert_eq!(agent.run(&["brief"]).0, 4);
    }
}
