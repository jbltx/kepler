use kepler_ecs::codec::{Reader, Writer};
use kepler_protocol::{
    ContentHash, InputValue, Path, Pattern, Revision, Seed, SessionId, StateHash,
    edit::{Change, Edit},
    hub::{Call, Code, FromHub, Refusal, Reply, Request},
    playtest::{Script, Step},
    replay::{Command, Entry, Event, FORMAT, Header, Replay, Snapshot},
};
use serde_json::{from_value, json, to_value};

fn path(text: &str) -> Path {
    Path::parse(text).unwrap()
}

#[test]
fn a_path_stays_inside_the_project() {
    for good in [
        "a.json",
        "a/b.json",
        "a/b.json#/x/0",
        "a.json#/~0~1",
        "a.json#/",
        ".gitignore",
    ] {
        assert_eq!(path(good).to_string(), good);
    }
    for bad in [
        "",
        "/etc/passwd",
        "../a",
        "a/../b",
        "a/..",
        ".",
        "a/./b",
        "a//b",
        "a/",
        "C:/a",
        "c:a",
        "a\\..\\b",
        "a\0",
        "a. ",
        "a.",
        "... /a",
        "#/x",
        "a#",
        "a#x",
        "a#/~2",
        "a#/~",
        "a#/x~",
    ] {
        assert!(Path::parse(bad).is_err(), "{bad:?}");
        assert!(from_value::<Path>(json!(bad)).is_err(), "{bad:?}");
    }
}

/// A name has to work as a file on every platform, in a path and in a pattern.
#[test]
fn names_are_portable() {
    for good in [
        "effects/GE_Burn.json",
        "README.md",
        ".gitignore",
        "a-b/v1.2.json",
        // Close to a device name, but not one.
        "console.json",
        "com.json",
        "COM10",
        "a.con",
    ] {
        assert!(Path::parse(good).is_ok(), "{good:?}");
        assert!(Pattern::parse(good).is_ok(), "{good:?}");
    }
    for bad in [
        "levels/CON.json",
        "con",
        "aux/a.json",
        "Nul.tar.gz",
        "prn.",
        "COM1",
        "com0.json",
        "lpt9.txt",
        "a?b.json",
        "a*b.json",
        "a<b",
        "a>b",
        "a|b",
        "a\"b",
        "a:b",
        "a\\b",
        "a b.json",
        "GE_BUR~1.JSO",
        // `é` as one character, and as `e` with an accent.
        "caf\u{e9}.json",
        "cafe\u{301}.json",
    ] {
        assert!(Path::parse(bad).is_err(), "{bad:?}");
        assert!(Pattern::parse(bad).is_err(), "{bad:?}");
        assert!(Pattern::parse(&format!("{bad}/**")).is_err(), "{bad:?}");
    }
    // Only a pattern can hold `*`.
    assert!(Path::parse("a/*").is_err());
    assert!(Path::parse("a/**").is_err());
}

/// On macOS and Windows both spellings open one file.
#[test]
fn case_does_not_tell_documents_apart() {
    let (upper, lower) = (path("Scenes/Level.json"), path("scenes/level.json"));
    assert!(upper.overlaps(&lower));
    assert!(path("Scenes/Level.json#/a").overlaps(&lower));
    // The author's spelling is kept, and keys in a document do have a case.
    assert_eq!(upper.to_string(), "Scenes/Level.json");
    assert!(!path("a.json#/Key").overlaps(&path("a.json#/key")));

    let pattern = |text| Pattern::parse(text).unwrap();
    for text in ["SCENES/**", "SCENES/*", "*/LEVEL.json", "scenes/level.JSON"] {
        assert!(pattern(text).matches(&upper), "{text}");
        assert!(
            pattern(text).overlaps(&pattern("scenes/level.json")),
            "{text}"
        );
    }
}

#[test]
fn paths_overlap_when_one_holds_the_other() {
    let burn = path("e/burn.json#/period");
    assert!(burn.overlaps(&path("e/burn.json")));
    assert!(burn.overlaps(&burn));
    assert!(burn.overlaps(&path("e/burn.json#/period/x")));
    assert!(!burn.overlaps(&path("e/burn.json#/periodic")));
    assert!(!burn.overlaps(&path("e/burn.json2")));
    assert_eq!(burn.parent(), Some(path("e/burn.json")));
    assert_eq!(path("e/burn.json").parent(), None);
}

#[test]
fn an_array_change_writes_the_whole_array() {
    let writes = |change: Change| change.writes().to_string();
    let at = |p| path(p);
    assert_eq!(
        writes(Change::Remove {
            path: at("a#/list/3")
        }),
        "a#/list"
    );
    assert_eq!(
        writes(Change::Remove {
            path: at("a#/map/key")
        }),
        "a#/map/key"
    );
    assert_eq!(writes(Change::Remove { path: at("a") }), "a");
    let value = json!(1);
    assert_eq!(
        writes(Change::Insert {
            path: at("a#/list/-"),
            value: value.clone()
        }),
        "a#/list"
    );
    assert_eq!(
        writes(Change::Set {
            path: at("a#/list/3"),
            value
        }),
        "a#/list/3"
    );
}

#[test]
fn patterns() {
    let pattern = |text| Pattern::parse(text).unwrap();
    let fire = pattern("abilities/fire/**");
    assert!(fire.matches(&path("abilities/fire/a.json#/x")));
    assert!(fire.matches(&path("abilities/fire/deep/a.json")));
    assert!(!fire.matches(&path("abilities/fire")));
    assert!(!fire.matches(&path("abilities/firework/a.json")));
    assert!(pattern("scenes/*/lights.json").matches(&path("scenes/a/lights.json")));
    assert!(!pattern("scenes/*/lights.json").matches(&path("scenes/a/b/lights.json")));

    for (a, b, expected) in [
        ("a/**", "a/b/c", true),
        ("a/**", "*/b", true),
        ("a/**", "a", false),
        ("a/*/c", "a/b/*", true),
        ("a/*", "b/*", false),
        ("**", "a", true),
        ("a/**", "a/b/**", true),
    ] {
        assert_eq!(pattern(a).overlaps(&pattern(b)), expected, "{a} {b}");
        assert_eq!(pattern(b).overlaps(&pattern(a)), expected, "{b} {a}");
    }
    for bad in ["../**", "/a/*", "a/**/b", "a*", "a/*.json", "", "***"] {
        assert!(Pattern::parse(bad).is_err(), "{bad:?}");
    }
}

/// Every step kind of the UGAS playtest docs, and ours.
#[test]
fn playtests_use_the_ugas_format() {
    let script = json!({ "steps": [
        { "set": { "Key.S": 1.0 } },
        { "set": { "Gamepad.LeftStick": [0.7, 0.7] }, "player": 1 },
        { "advance": 1.6 },
        { "expect": "player-1", "attributes": { "Health": 95.0 }, "tags": ["Burning"] },
        { "observe": "burnt" },
        { "save": "in-lava" },
        { "load": "in-lava" },
        { "load": "in-lava", "elapsed": 30.0 },
        { "destroy": "goblin-1" },
        { "unload": true },
    ] });
    let parsed: Script = from_value(script.clone()).unwrap();
    assert_eq!(to_value(&parsed).unwrap(), script);
    assert!(matches!(&parsed.steps[0], Step::Set(s) if s.set["Key.S"] == InputValue::One(1.0)));

    // Whole numbers, as people write them.
    from_value::<Step>(json!({ "set": { "Key.S": 1 } })).unwrap();
    for typo in [
        json!({ "sett": {} }),
        json!({ "advance": 1, "observe": "x" }),
        json!({ "set": { "K": 1 }, "playr": 1 }),
        json!({ "set": { "K": [1] } }),
        json!({ "set": { "K": [1, 2, 3, 4] } }),
        json!({ "expect": "a", "tag": ["x"] }),
    ] {
        assert!(from_value::<Step>(typo.clone()).is_err(), "{typo}");
    }
}

#[test]
fn hashes_are_hex_in_json() {
    let hash = StateHash(0x00ab_ffff_ffff_ffff);
    assert_eq!(to_value(hash).unwrap(), json!("00abffffffffffff"));
    assert_eq!(
        from_value::<StateHash>(json!("00abffffffffffff")).unwrap(),
        hash
    );
    for bad in [
        json!("abffffffffffff"),
        json!("00ABffffffffffff"),
        json!("+0abffffffffffff"),
        json!(1),
    ] {
        assert!(from_value::<StateHash>(bad).is_err());
    }
    let content = ContentHash([7; 32]);
    assert_eq!(
        from_value::<ContentHash>(to_value(content).unwrap()).unwrap(),
        content
    );
}

#[test]
fn requests_refuse_what_they_do_not_know() {
    let call = json!({ "id": 1, "session": "s", "request": { "type": "edit", "workspace": null, "edit": {
        "base": 4, "reads": ["e/burn.json#/duration"], "why": "burn felt slow",
        "changes": [{ "do": "set", "path": "e/burn.json#/period", "value": 0.5 }],
    } } });
    let parsed: Call = from_value(call.clone()).unwrap();
    let edit = Edit {
        base: Revision(4),
        reads: vec![path("e/burn.json#/duration")],
        changes: vec![Change::Set {
            path: path("e/burn.json#/period"),
            value: json!(0.5),
        }],
        why: "burn felt slow".into(),
    };
    assert_eq!(parsed.session, Some(SessionId("s".into())));
    assert_eq!(
        parsed.request,
        Request::Edit {
            edit,
            workspace: None
        }
    );
    assert_eq!(to_value(&parsed).unwrap(), call);

    let typo = json!({ "type": "claim", "what": ["a/**"], "why": "", "exclusive": false, "x": 1 });
    assert!(from_value::<Request>(typo).is_err());
    let outside = json!({ "type": "read", "paths": ["../secrets"], "workspace": null });
    assert!(from_value::<Request>(outside).is_err());
    let task = json!({ "type": "addTask", "title": "t", "doneWhen": "d" });
    from_value::<Request>(task).unwrap();
}

#[test]
fn replies_survive_json() {
    let refusal = Refusal {
        code: Code::NoSession,
        message: "open a new session".into(),
    };
    for result in [Ok(Reply::Done), Err(refusal)] {
        let reply = FromHub::Reply {
            id: 3,
            result,
            inbox: vec![],
        };
        let text = serde_json::to_string(&reply).unwrap();
        assert_eq!(serde_json::from_str::<FromHub>(&text).unwrap(), reply);
    }
}

#[test]
fn a_replay_survives_both_encodings() {
    let input = [
        ("Key.D".to_owned(), InputValue::One(1.0)),
        ("Stick".to_owned(), InputValue::Two([0.1, -0.7])),
    ];
    let hash = ContentHash([9; 32]);
    let entry = |tick, event| Entry { tick, event };
    let replay = Replay {
        header: Header {
            format: FORMAT,
            build: hash,
            content: hash,
            scripts: hash,
            seed: Seed(u64::MAX),
            scene: "arena".into(),
            start: 0,
        },
        journal: vec![
            entry(0, Event::Join { player: 0 }),
            entry(
                3,
                Event::Input {
                    player: 0,
                    values: input.into(),
                },
            ),
            entry(
                4,
                Event::Answer {
                    question: 1,
                    text: "attack".into(),
                },
            ),
            entry(
                5,
                Event::Command(Command::SetAttribute {
                    instance: "goblin-1".into(),
                    attribute: "Health".into(),
                    value: 0.1 + 0.2,
                }),
            ),
            entry(6, Event::Command(Command::UnloadScene)),
        ],
        snapshots: vec![Snapshot {
            tick: 2,
            state: vec![1, 2, 255],
        }],
        hashes: vec![StateHash(u64::MAX), StateHash(0)],
    };
    let text = serde_json::to_string(&replay).unwrap();
    assert_eq!(serde_json::from_str::<Replay>(&text).unwrap(), replay);

    let mut writer = Writer::new();
    writer.value(&replay).unwrap();
    let bytes = writer.into_bytes();
    let mut reader = Reader::new(&bytes);
    assert_eq!(reader.value::<Replay>().unwrap(), replay);
    assert!(reader.is_empty());
}
