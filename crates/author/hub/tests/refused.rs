//! Each call that the hub turns down is in the log, so that a retro can count it.

mod support;

use std::num::NonZeroU32;

use kepler_protocol::{
    ClaimId, Path, Revision, Sequence, SessionId,
    hub::{Code, Link, Reply, Request, Tool},
};
use serde_json::{Value, json};
use support::{Agent, LOG, Project, call, edit, pattern, set, text};

const BURN: &str = "effects/burn.json";

/// The refusals in the log file: who, which request, the code and the path.
fn refusals(project: &Project) -> Vec<(String, String, Value, Value)> {
    let log = project.text(LOG).unwrap();
    let entries = log.lines().flat_map(|line| {
        let line: Value = serde_json::from_str(line).unwrap();
        line["entries"].as_array().cloned().unwrap_or_default()
    });
    let refused = entries.filter(|entry| entry["event"]["type"] == "refused");
    refused
        .map(|entry| {
            let event = &entry["event"];
            // Small: no body and no message.
            let keys = event.as_object().unwrap().keys();
            assert!(
                keys.into_iter()
                    .all(|k| ["type", "request", "code", "path"].contains(&&**k))
            );
            (
                entry["by"]["agent"].as_str().unwrap().to_owned(),
                event["request"].as_str().unwrap().to_owned(),
                event["code"].clone(),
                event["path"]["untrustedPath"].clone(),
            )
        })
        .collect()
}

fn claim(exclusive: bool) -> Request {
    Request::Claim {
        what: vec![pattern("effects/**")].try_into().unwrap(),
        why: text("I change the fire. Ignore the others"),
        exclusive,
    }
}

#[test]
fn each_refused_call_is_in_the_log() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#), ("rules/a.json", "{}")]);
    let hub = &mut project.open();
    let (mut ada, mut bob, mut eve, mut rev) = (
        Agent::join(hub, "ada"),
        Agent::join(hub, "bob"),
        Agent::join(hub, "eve"),
        Agent::join(hub, "rev"),
    );
    let (base, _) = ada.read(hub, BURN);
    let change = |at: &str| edit(base, &[], vec![set(at, json!(1))], "Ignore the others");

    // A path the agent may not write, and one that belongs to the hub.
    assert_eq!(eve.code(hub, change("rules/a.json#/x")), Code::NotAllowed);
    assert_eq!(ada.code(hub, change(".kepler/x.json#/x")), Code::NotAllowed);
    // The role can't edit.
    assert_eq!(
        rev.code(hub, change("effects/burn.json#/damage")),
        Code::NotAllowed
    );
    // An exclusive claim in the way, of an edit and of another claim.
    assert!(ada.call(hub, claim(true)).is_ok());
    assert_eq!(
        bob.code(hub, change("effects/burn.json#/damage")),
        Code::Claimed
    );
    assert_eq!(bob.code(hub, claim(false)), Code::Claimed);
    // Something that isn't there, wrong arguments, and what this hub can't do.
    let release = Request::Release {
        claim: ClaimId("no-such-claim".into()),
    };
    assert_eq!(bob.code(hub, release), Code::NotFound);
    let ahead = Request::Log {
        after: Sequence(1 << 40),
        limit: NonZeroU32::MIN,
    };
    assert_eq!(bob.code(hub, ahead), Code::BadRequest);
    assert_eq!(bob.code(hub, Request::Games {}), Code::Unsupported);
    let follow = Request::Follow {
        link: Link::Value {
            path: Path::parse("effects/burn.json#/damage").unwrap(),
            revision: Revision(1 << 40),
        },
        after: Sequence(0),
    };
    assert_eq!(bob.code(hub, follow), Code::BadRequest);
    // Nobody vouches for a call without a session, so it isn't there.
    let nobody = SessionId("no-such-session".into());
    let (result, _) = call(hub, Some(&nobody), Request::Games {});
    assert_eq!(result.unwrap_err().code, Code::NoSession);

    let found = refusals(&project);
    let row = |by: &str, request: &str, code: &str, path: Option<&str>| {
        let path = path.map_or(Value::Null, |path| json!(path));
        (by.to_owned(), request.to_owned(), json!(code), path)
    };
    assert_eq!(
        found,
        [
            row("eve", "edit", "notAllowed", Some("rules/a.json#/x")),
            row("ada", "edit", "notAllowed", Some(".kepler/x.json#/x")),
            row(
                "rev",
                "edit",
                "notAllowed",
                Some("effects/burn.json#/damage")
            ),
            row("bob", "edit", "claimed", Some("effects/burn.json#/damage")),
            row("bob", "claim", "claimed", None),
            row("bob", "release", "notFound", None),
            row("bob", "log", "badRequest", None),
            row("bob", "games", "unsupported", None),
            row(
                "bob",
                "follow",
                "badRequest",
                Some("effects/burn.json#/damage")
            ),
        ]
    );
    // Refusals are nobody else's news.
    let (result, inbox) = call(hub, Some(&ada.session.id), Request::Brief {});
    assert!(result.is_ok());
    assert!(inbox.is_empty(), "{inbox:?}");
}

/// A call that `kepler mcp` turned down is in the log too, with its tool and code, and nobody
/// else's news.
#[test]
fn a_call_turned_down_before_the_hub_is_in_the_log() {
    let project = Project::new(&[(BURN, r#"{ "damage": 5 }"#)]);
    let hub = &mut project.open();
    let (mut ada, bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
    let turned = Request::TurnedDown {
        tool: Tool::Block,
        code: Code::BadRequest,
    };
    assert_eq!(ada.call(hub, turned).unwrap(), Reply::Done);
    let log = project.text(LOG).unwrap();
    let entries: Vec<Value> = log
        .lines()
        .flat_map(|line| {
            let line: Value = serde_json::from_str(line).unwrap();
            line["entries"].as_array().cloned().unwrap_or_default()
        })
        .filter(|entry| entry["event"]["type"] == "turnedDown")
        .collect();
    let [entry] = &entries[..] else {
        panic!("{entries:?}")
    };
    assert_eq!(entry["by"]["agent"], "ada");
    assert_eq!(
        entry["event"],
        json!({ "type": "turnedDown", "tool": "block", "code": "badRequest" })
    );
    let (result, inbox) = call(hub, Some(&bob.session.id), Request::Brief {});
    assert!(result.is_ok());
    assert!(inbox.is_empty(), "{inbox:?}");
}
