//! `kepler play` records a run, and `kepler replay` checks it, branches it and compares two.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU32, Ordering::SeqCst},
};

use serde_json::{Value, json};

struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Folder {
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "replay-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        );
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self(root)
    }

    fn write(&self, file: &str, value: &Value) -> String {
        let path = self.0.join(file);
        fs::write(&path, value.to_string()).unwrap();
        path.to_str().unwrap().to_owned()
    }

    fn path(&self, file: &str) -> String {
        self.0.join(file).to_str().unwrap().to_owned()
    }
}

/// Exit code, standard output and standard error.
fn kepler(args: &[&str]) -> (i32, String, String) {
    let Output {
        status,
        stdout,
        stderr,
    } = Command::new(env!("CARGO_BIN_EXE_kepler"))
        .args(args)
        .output()
        .unwrap();
    (
        status.code().unwrap(),
        String::from_utf8(stdout).unwrap(),
        String::from_utf8(stderr).unwrap(),
    )
}

fn script(damage: f64, expect: f64) -> Value {
    json!({
        "seed": 7,
        "scene": {
            "effects": [{
                "name": "GE_Burn", "duration": {"seconds": 3.0}, "period": {"seconds": 0.5},
                "modifiers": [{"attribute": "Health", "operation": "add", "value": -damage}]
            }],
            "controllers": [{"name": "GC_Rover", "attributes": [{"name": "Health", "base": 100.0}]}],
            "entities": [{"name": "rover", "controller": "GC_Rover"}]
        },
        "steps": [
            {"set": {"apply": {"effect": "GE_Burn", "to": "rover"}}},
            {"advance": 1200},
            {"observe": "rover.Health", "expect": expect}
        ]
    })
}

#[test]
fn a_recorded_run_checks_out() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 70.0));

    let (code, out, err) = kepler(&["play", "--script", &burn]);
    assert_eq!((code, err.as_str()), (0, ""));
    let replay = folder.path("burn.replay");
    assert_eq!(
        out,
        format!("@1200 rover.Health = 70\nrecorded 1200 ticks in {replay}\n")
    );

    let (code, out, err) = kepler(&["replay", "check", &replay, "--script", &burn]);
    assert_eq!((code, err.as_str()), (0, ""));
    let (same, hash) = out.split_once(", state hash ").unwrap();
    assert_eq!(same, "the run is the same: 1200 ticks, 3 snapshots");
    assert_eq!(hash.len(), "0123456789abcdef at the end\n".len(), "{out}");
}

#[test]
fn a_wrong_value_fails_and_still_records() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 80.0));
    let out = folder.path("elsewhere.replay");
    let (code, stdout, _) = kepler(&["play", "--script", &burn, "--out", &out]);
    assert_eq!(code, 1);
    assert!(stdout.starts_with("@1200 rover.Health = 70, expected 80\n"));
    assert!(fs::metadata(&out).is_ok());
}

/// Plays `script`, which must be refused for its output, and leave `kept` as it is.
#[track_caller]
fn keeps(kept: &str, script: &str, out: Option<&str>) {
    let before = fs::read(kept).unwrap();
    let mut args = vec!["play", "--script", script];
    args.extend(out.iter().flat_map(|out| ["--out", out]));
    let (code, stdout, err) = kepler(&args);
    assert_eq!(fs::read(kept).unwrap(), before, "{args:?}");
    assert_eq!((code, stdout.as_str()), (2, ""), "{args:?}");
    assert!(
        err.contains(": this file exists and isn't a replay, so it is kept."),
        "{err}"
    );
}

#[test]
fn a_replay_never_replaces_its_script() {
    let folder = Folder::new();
    let named = folder.write("named.replay", &script(5.0, 70.0));
    keeps(&named, &named, None);

    let burn = folder.write("burn.json", &script(5.0, 70.0));
    keeps(&burn, &burn, Some(&burn));
    keeps(&burn, &burn, Some(&folder.path("./burn.json")));

    let hard = folder.path("hard.replay");
    fs::hard_link(&burn, &hard).unwrap();
    keeps(&burn, &burn, Some(&hard));

    // Only where the disk takes both for one name, as on most Macs.
    let upper = folder.path("BURN.JSON");
    if fs::metadata(&upper).is_ok() {
        keeps(&burn, &burn, Some(&upper));
    }

    #[cfg(unix)]
    {
        let link = folder.path("burn.replay");
        std::os::unix::fs::symlink(&burn, &link).unwrap();
        keeps(&burn, &burn, None);
        keeps(&burn, &link, Some(&burn));
    }
}

#[test]
fn only_a_replay_or_an_empty_file_is_replaced() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 70.0));
    let notes = folder.write("notes.txt", &json!("mine"));
    keeps(&notes, &burn, Some(&notes));

    let (code, _, err) = kepler(&["play", "--script", &burn, "--out", &folder.path("")]);
    assert_eq!(code, 2);
    assert!(err.contains(": this is a folder"), "{err}");

    let out = folder.path("out.replay");
    // A replay of another format, and an empty file.
    for old in [&b"KRPL\xff\xff\xff\xff"[..], b""] {
        fs::write(&out, old).unwrap();
        assert_eq!(kepler(&["play", "--script", &burn, "--out", &out]).0, 0);
        let (code, _, err) = kepler(&["replay", "check", &out, "--script", &burn]);
        assert_eq!((code, err.as_str()), (0, ""));
    }
}

#[test]
fn a_misspelled_input_is_refused() {
    let folder = Folder::new();
    let mut typo = script(5.0, 70.0);
    typo["steps"][0]["set"]["apply"]["levle"] = json!(3);
    let typo = folder.write("typo.json", &typo);
    let (code, _, err) = kepler(&["play", "--script", &typo]);
    assert_eq!(code, 2);
    assert!(err.contains("unknown field `levle`"), "{err}");
    assert!(fs::metadata(folder.path("typo.replay")).is_err());
}

#[test]
fn a_replay_with_other_content_is_refused() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 70.0));
    assert_eq!(kepler(&["play", "--script", &burn]).0, 0);
    let replay = folder.path("burn.replay");

    let stronger = folder.write("stronger.json", &script(20.0, 70.0));
    let (code, out, err) = kepler(&["replay", "check", &replay, "--script", &stronger]);
    assert_eq!((code, out.as_str()), (1, ""));
    assert!(
        err.starts_with(&format!("{replay}: the replay was recorded with content ")),
        "{err}"
    );
    assert!(
        err.trim_end()
            .ends_with("play it with the content that it was recorded with")
    );
}

#[test]
fn a_damaged_or_changed_replay_is_refused() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 70.0));
    assert_eq!(kepler(&["play", "--script", &burn]).0, 0);
    let replay = folder.path("burn.replay");
    let bytes = fs::read(&replay).unwrap();

    let mut damaged = bytes.clone();
    *damaged.last_mut().unwrap() ^= 1;
    fs::write(&replay, &damaged).unwrap();
    let (code, _, err) = kepler(&["replay", "check", &replay, "--script", &burn]);
    assert_eq!(code, 1);
    assert_eq!(
        err,
        format!("{replay}: the replay is damaged: its checksum is wrong\n")
    );

    let gone = folder.path("gone.replay");
    let (code, _, err) = kepler(&["replay", "check", &gone, "--script", &burn]);
    assert_eq!(code, 1);
    assert!(err.starts_with(&format!("{gone}: ")));
}

#[test]
fn help_and_wrong_arguments() {
    for args in [&["play", "--help"][..], &["replay"], &["replay", "-h"]] {
        let (code, out, _) = kepler(args);
        assert_eq!(code, 0);
        assert!(out.starts_with("usage: kepler "), "{out}");
    }
    // The help of `replay` and `play` names only what they take, and no game of the gate's list.
    let words = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../gates/rules/genre-words.txt"
    );
    let words = std::fs::read_to_string(words).unwrap();
    let words: Vec<&str> = words
        .lines()
        .filter(|w| !w.is_empty() && !w.starts_with('#'))
        .collect();
    assert!(!words.is_empty());
    let (_, replay, _) = kepler(&["replay", "--help"]);
    assert!(replay.contains("--project <folder>"), "{replay}");
    assert!(!replay.contains("--documents"), "{replay}");
    let (_, play, _) = kepler(&["play", "--help"]);
    for help in [replay, play] {
        let lower = help.to_lowercase();
        for word in &words {
            assert!(!lower.contains(word), "{word} in {help}");
        }
    }
    let folder = Folder::new();
    let missing = folder.path("missing.json");
    for (args, why) in [
        (
            &["play"][..],
            "say which script to play with --script <file>",
        ),
        (&["play", "--loud"], "invalid option '--loud'"),
        (&["replay", "check"], "say which replay to check"),
        (&["replay", "undo"], "there is no command `undo`"),
        (&["replay", "check", "a", "b"], "unexpected argument \"b\""),
        (
            &["replay", "check", "a", "--out", "b"],
            "invalid option '--out'",
        ),
        (
            &["replay", "check", "a", "--script", "b", "--script", "c"],
            "invalid option '--script'",
        ),
        (&["replay", "branch"], "say which replay to branch"),
        (
            &["replay", "branch", "a"],
            "say where it branches, such as @120",
        ),
        (
            &["replay", "branch", "a", "120"],
            "`120` is no tick: write it as @120",
        ),
        (
            &["replay", "branch", "a", "@-1"],
            "`@-1` is no tick: write it as @120",
        ),
        (
            &["replay", "branch", "a", "@1"],
            "say what changes, with --scene or --steps",
        ),
        (
            &["play", "--script", &missing, "--game", "chess"],
            "this program doesn't know the game `chess`, only `scene` and `kepler-runtime`",
        ),
        (
            &["play", "--script", &missing, "--documents", "."],
            "invalid option '--documents'",
        ),
        (&["replay", "diff", "a"], "say which two replays to compare"),
        (
            &["replay", "check", "a", "--documents", "b"],
            "invalid option '--documents'",
        ),
        (&["play", "--script", &missing], &missing),
    ] {
        let (code, _, err) = kepler(args);
        assert_eq!(code, 2, "{args:?}");
        assert!(err.starts_with(why), "{err}");
        assert!(err.contains("--help` for how to use it."));
    }
    let broken = folder.write("broken.json", &json!({"seed": 1}));
    let (code, _, err) = kepler(&["play", "--script", &broken]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with(&format!("{broken}: missing field `scene`")),
        "{err}"
    );
}

/// Plays a script, and gives the path of its replay.
#[track_caller]
fn recorded(folder: &Folder, name: &str, script: &Value) -> (String, String) {
    let path = folder.write(&format!("{name}.json"), script);
    let (code, _, err) = kepler(&["play", "--script", &path]);
    assert_eq!((code, err.as_str()), (0, ""));
    (path, folder.path(&format!("{name}.replay")))
}

/// The JSON that a command prints with `--json`, and its exit code.
#[track_caller]
fn answer(args: &[&str]) -> (i32, Value) {
    let args = [args, &["--json"]].concat();
    let (code, out, err) = kepler(&args);
    assert_eq!(err, "");
    assert_eq!(out.lines().count(), 1);
    (code, serde_json::from_str(&out).unwrap())
}

/// "What if damage were 20?"
#[test]
fn a_branch_with_more_damage() {
    let folder = Folder::new();
    let (weak, replay) = recorded(&folder, "weak", &script(5.0, 70.0));
    let strong = folder.write("strong.json", &script(20.0, 0.0));
    let before = fs::read(&replay).unwrap();

    // One of the six executions has happened.
    let args = [
        "replay", "branch", &replay, "@40", "--script", &weak, "--scene", &strong,
    ];
    let (code, out, err) = kepler(&args);
    assert_eq!((code, err.as_str()), (0, ""));
    let branch = folder.path("weak@40.replay");
    assert_eq!(
        out,
        format!("recorded ticks 40 to 1200 in {branch}, with other content\n")
    );
    assert_eq!(fs::read(&replay).unwrap(), before);

    let (code, out, _) = kepler(&["replay", "check", &branch, "--script", &strong]);
    assert_eq!(code, 0);
    assert!(
        out.starts_with("the run is the same: 1160 ticks, 2 snapshots, state hash ")
            && out.contains(" at the end\nit goes on from tick 40 of run "),
        "{out}"
    );
    let (code, _, err) = kepler(&["replay", "check", &branch, "--script", &weak]);
    assert_eq!(code, 1);
    assert!(err.contains("was recorded with content"), "{err}");

    let (code, out, err) = kepler(&[
        "replay", "diff", &replay, &branch, "--script", &weak, "--script", &strong,
    ]);
    assert_eq!((code, err.as_str()), (1, ""));
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines[0].starts_with("different content: "), "{out}");
    assert_eq!(
        lines[1..],
        [
            "b goes on from tick 40 of a",
            "first difference at tick 61",
            "different parts: ugas.controller",
            "rover.Health: 90 in a, 75 in b",
            "rover.Health.base: 90 in a, 75 in b",
        ]
    );

    // The other way round, and as JSON.
    let (code, found) = answer(&[
        "replay", "diff", &branch, &replay, "--script", &strong, "--script", &weak,
    ]);
    assert_eq!(code, 1);
    assert_eq!(found["same"], json!(false));
    assert_eq!(
        found["shared"],
        json!({"first": 40, "last": 1200, "differs": 61})
    );
    assert_eq!(found["a"]["ticks"], json!([40, 1200]));
    assert_eq!(found["a"]["origin"]["run"], found["b"]["run"]);
    assert_eq!(found["a"]["origin"]["tick"], 40);
    assert_eq!(found["b"]["origin"], Value::Null);
    assert_eq!(found["header"][0]["what"], "content");
    assert_eq!(
        found["a"]["origin"]["content"], found["header"][0]["b"],
        "the content that the branch left"
    );
    assert_eq!(found["inputs"], Value::Null);
    assert_eq!(
        found["state"],
        json!({"parts": ["ugas.controller"], "values": [
            {"entity": "rover", "name": "Health", "kind": "current", "a": 75.0, "b": 90.0},
            {"entity": "rover", "name": "Health", "kind": "base", "a": 75.0, "b": 90.0},
        ]})
    );
    let (_, out, _) = kepler(&["replay", "diff", &branch, &replay]);
    assert!(out.contains("\na goes on from tick 40 of b\n"), "{out}");
}

#[test]
fn a_branch_with_other_steps() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let steps = folder.write(
        "steps.json",
        &json!([
            {"set": {"apply": {"effect": "GE_Burn", "to": "rover"}}},
            {"advance": 31},
            {"observe": "rover.Health", "expect": 1},
            {"observe": "rover.Health.base", "expect": 85}
        ]),
    );
    let out = folder.path("twice.replay");
    let args = [
        "replay", "branch", &replay, "@40", "--script", &burn, "--steps", &steps, "--out", &out,
    ];
    let (code, text, err) = kepler(&args);
    assert_eq!((code, err.as_str()), (1, ""));
    assert_eq!(
        text,
        format!(
            "@71 rover.Health = 85, expected 1\n@71 rover.Health.base = 85\n\
             recorded ticks 40 to 71 in {out}, with the same content\n"
        )
    );
    // The older branch is replaced.
    let (code, found) = answer(&args);
    assert_eq!(code, 1);
    assert_eq!(found["replay"], json!(out));
    assert_eq!(found["ticks"], json!([40, 71]));
    assert_eq!(found["origin"]["content"], found["content"]);
    assert_eq!(
        found["printed"],
        json!([
            {"tick": 71, "path": "rover.Health", "value": 85.0, "expected": 1.0},
            {"tick": 71, "path": "rover.Health.base", "value": 85.0},
        ])
    );

    let (code, text, _) = kepler(&["replay", "diff", &replay, &out, "--script", &burn]);
    assert_eq!(code, 1);
    assert_eq!(
        text,
        "b goes on from tick 40 of a\n\
         first difference at tick 40, the first one that both have\n\
         a has ticks 0 to 1200, b has ticks 40 to 71\n\
         input in b: {\"apply\":{\"effect\":\"GE_Burn\",\"level\":null,\"to\":\"rover\"}}\n\
         different parts: ugas.clock, ugas.controller, ugas.events\n\
         rover (active effects): GE_Burn until 3 s in a, GE_Burn until 3 s, GE_Burn until 3.6666666666666665 s in b\n"
    );
}

/// An input that the run had at the very tick is in the state of the branch already.
/// Attributes with names that look like other values, where only the hidden value differs.
#[test]
fn diff_tells_values_with_similar_names_apart() {
    let folder = Folder::new();
    let run = |file: &str, steps: &Value| {
        let mut script = script(0.0, 0.0);
        script["scene"]["effects"] = json!([
            {"name": "GE_Name", "duration": "infinite",
             "modifiers": [{"attribute": "effects", "operation": "add", "value": 1.0}]},
            {"name": "GE_Base", "duration": "infinite",
             "modifiers": [{"attribute": "Health.base", "operation": "add", "value": 1.0}]},
            {"name": "nothing", "duration": "infinite"}
        ]);
        script["scene"]["controllers"][0]["attributes"] = json!([
            {"name": "Health", "base": 1.0}, {"name": "Health.base", "base": 2.0},
            {"name": "effects", "base": 3.0}
        ]);
        script["steps"] = steps.clone();
        recorded(&folder, file, &script)
    };
    let apply = |effect: &str| json!([{"set": {"apply": {"effect": effect, "to": "rover"}}}, {"advance": 1}]);
    let (script, none) = run("none", &json!([{"advance": 1}]));
    for (file, effect, line, value) in [
        (
            "name",
            "GE_Name",
            Some("rover.effects: 3 in a, 4 in b"),
            json!({"entity": "rover", "name": "effects", "kind": "current", "a": 3.0, "b": 4.0}),
        ),
        (
            "base",
            "GE_Base",
            Some("rover.\"Health.base\": 2 in a, 3 in b"),
            json!({"entity": "rover", "name": "Health.base", "kind": "current", "a": 2.0, "b": 3.0}),
        ),
        ("nothing", "nothing", None, Value::Null),
    ] {
        let (_, other) = run(file, &apply(effect));
        let args = ["replay", "diff", &none, &other, "--script", &script];
        let (code, out, _) = kepler(&args);
        assert_eq!(code, 1);
        let effects = format!("rover (active effects): (nothing) in a, {effect} in b");
        let mut lines: Vec<&str> = line.into_iter().collect();
        lines.push(&effects);
        assert!(out.ends_with(&format!("\n{}\n", lines.join("\n"))), "{out}");

        let mut values = vec![value];
        values.retain(|value| !value.is_null());
        values.push(
            json!({"entity": "rover", "name": null, "kind": "effects", "a": "", "b": effect}),
        );
        assert_eq!(answer(&args).1["state"]["values"], json!(values));
    }
}

#[test]
fn a_branch_at_an_input_keeps_it() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let again = json!([{"set": {"apply": {"effect": "GE_Burn", "to": "rover"}}}]);
    let again = folder.write("again.json", &again);
    let branch = folder.path("burn@0.replay");
    let args = [
        "replay", "branch", &replay, "@0", "--script", &burn, "--steps", &again,
    ];
    assert_eq!(kepler(&args).0, 0);
    let one = json!([{"apply": {"effect": "GE_Burn", "to": "rover", "level": null}}]);
    let (_, found) = answer(&["replay", "diff", &replay, &branch]);
    assert_eq!(found["inputs"], json!({"a": [], "b": one}));
    assert_eq!(found["state"], Value::Null);
    let (_, found) = answer(&["replay", "diff", &branch, &replay]);
    assert_eq!(found["inputs"], json!({"a": one, "b": []}));
}

#[test]
fn a_branch_never_replaces_its_replay_or_another_file() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let before = fs::read(&replay).unwrap();
    let hard = folder.path("hard.replay");
    fs::hard_link(&replay, &hard).unwrap();
    let steps = folder.write("steps.json", &json!([]));
    for (out, why) in [
        (&replay, "this is the replay to branch, so it is kept"),
        (&hard, "this is the replay to branch, so it is kept"),
        (&burn, "this file exists and isn't a replay, so it is kept"),
    ] {
        let kept = fs::read(out).unwrap();
        let (code, _, err) = kepler(&[
            "replay", "branch", &replay, "@40", "--script", &burn, "--steps", &steps, "--out", out,
        ]);
        assert_eq!(code, 2);
        assert!(err.starts_with(&format!("{out}: {why}")), "{err}");
        assert_eq!(fs::read(out).unwrap(), kept);
    }
    assert_eq!(fs::read(&replay).unwrap(), before);
}

#[test]
fn a_branch_that_cannot_run_writes_nothing() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let mut healthy = script(5.0, 70.0);
    healthy["scene"]["controllers"][0]["attributes"][0]["base"] = json!(200.0);
    let healthy = folder.write("healthy.json", &healthy);
    let mut without = script(5.0, 70.0);
    without["scene"]["effects"] = json!([]);
    let without = folder.write("without.json", &without);
    let steps = folder.write("steps.json", &json!([{"observe": "rover.Power"}]));
    let typo = folder.write("typo.json", &json!([{"advnace": 1}]));
    let branch = |tick: &str, option: &str, file: &str| {
        kepler(&[
            "replay", "branch", &replay, tick, "--script", &burn, option, file,
        ])
    };
    for (tick, option, file, code, why) in [
        (
            "@40",
            "--scene",
            &healthy,
            2,
            "a run that goes on can't change the attributes of `GC_Rover` or their base values",
        ),
        (
            "@40",
            "--scene",
            &without,
            2,
            "tick 40: the snapshot doesn't fit: the content lacks",
        ),
        (
            "@40",
            "--steps",
            &steps,
            2,
            "step 1: `rover.Power` is no value",
        ),
        (
            "@40",
            "--steps",
            &typo,
            2,
            &format!("{typo}: unknown field"),
        ),
        (
            "@1201",
            "--steps",
            &steps,
            2,
            "the run has no tick 1201: it goes from tick 0 to 1200",
        ),
    ] {
        let (found, out, err) = branch(tick, option, file);
        assert_eq!((found, out.as_str()), (code, ""), "{err}");
        assert!(err.starts_with(why), "{err}");
    }
    assert!(fs::metadata(folder.path("burn@40.replay")).is_err());

    // The script must be the one of the replay.
    let (code, _, err) = kepler(&[
        "replay", "branch", &replay, "@40", "--script", &healthy, "--scene", &burn,
    ]);
    assert_eq!(code, 1);
    assert!(err.contains("was recorded with content"), "{err}");
}

#[test]
fn diff_of_runs_with_the_same_states() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let same = "the same states from tick 0 to 1200\n";
    let (code, out, _) = kepler(&["replay", "diff", &replay, &replay]);
    assert_eq!((code, out.as_str()), (0, same));

    // Another scene and seed, which change no state.
    let mut other = script(5.0, 70.0);
    other["scene"]["effects"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "GE_Unused"}));
    let (unused, other) = recorded(&folder, "other", &other);
    let (code, out, _) = kepler(&["replay", "diff", &replay, &other]);
    assert_eq!(code, 0);
    assert!(out.starts_with("different content: "), "{out}");
    assert!(out.ends_with(same), "{out}");
    let (code, found) = answer(&["replay", "diff", &replay, &other]);
    assert_eq!((code, &found["same"]), (0, &json!(true)));

    // One script doesn't fit both.
    let (code, _, err) = kepler(&["replay", "diff", &replay, &other, "--script", &burn]);
    assert_eq!(code, 1);
    assert!(err.starts_with(&format!("{other}: ")), "{err}");
    assert!(err.trim_end().ends_with("by a second --script"), "{err}");
    // Each run takes the one that fits, in any order.
    for scripts in [[&unused, &burn], [&burn, &unused]] {
        let [first, second] = scripts;
        let args = [
            "replay", "diff", &replay, &other, "--script", first, "--script", second,
        ];
        assert_eq!(kepler(&args).0, 0);
    }
}

#[test]
fn diff_of_runs_with_other_ticks_or_seeds() {
    let folder = Folder::new();
    let (_, long) = recorded(&folder, "long", &script(5.0, 70.0));
    let mut short = script(5.0, 100.0);
    short["steps"][1]["advance"] = json!(20);
    let (short_script, short) = recorded(&folder, "short", &short);
    let ends = "a has ticks 0 to 1200, b has ticks 0 to 20\n";
    let (code, out, _) = kepler(&["replay", "diff", &long, &short]);
    assert_eq!(code, 1);
    assert_eq!(out, format!("the same states from tick 0 to 20\n{ends}"));

    let steps = folder.write("steps.json", &json!([{"advance": 5}]));
    assert_eq!(
        kepler(&[
            "replay",
            "branch",
            &long,
            "@30",
            "--script",
            &short_script,
            "--steps",
            &steps,
        ])
        .0,
        0
    );
    let (code, out, _) = kepler(&["replay", "diff", &short, &folder.path("long@30.replay")]);
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "no tick in common: a has ticks 0 to 20, b has ticks 30 to 35\n"
    );

    let mut seed = script(5.0, 70.0);
    seed["seed"] = json!(8);
    let (seed_script, seed) = recorded(&folder, "seed", &seed);
    let (code, out, _) = kepler(&["replay", "diff", &long, &seed, "--script", &seed_script]);
    assert_eq!(code, 1);
    assert_eq!(
        out,
        "different seed: 0000000000000007 in a, 0000000000000008 in b\n\
         first difference at tick 0, the first one that both have\n\
         different parts: ugas.controller\n\
         no attribute or active effect differs\n"
    );
    let (_, out, _) = kepler(&["replay", "diff", &long, &seed]);
    assert!(out.ends_with("give the content with --script to see what differs\n"));
}

#[test]
fn a_damaged_replay_has_no_branch_and_no_diff() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let mut bytes = fs::read(&replay).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    let damaged = folder.path("damaged.replay");
    fs::write(&damaged, &bytes).unwrap();
    // Format 1 had no branches.
    bytes[4..8].copy_from_slice(&1u32.to_le_bytes());
    let old = folder.path("old.replay");
    fs::write(&old, &bytes).unwrap();
    for (file, why) in [
        (&damaged, "the replay is damaged: its checksum is wrong"),
        (&old, "the replay has format 1, and this build reads format"),
    ] {
        for args in [
            &["replay", "diff", &replay, file][..],
            &["replay", "diff", file, &replay],
            &[
                "replay", "branch", file, "@1", "--script", &burn, "--scene", &burn,
            ],
        ] {
            let (code, out, err) = kepler(args);
            assert_eq!((code, out.as_str()), (1, ""));
            assert!(err.starts_with(&format!("{file}: {why}")), "{err}");
        }
    }
}

#[test]
fn check_answers_in_json() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let (code, found) = answer(&["replay", "check", &replay, "--script", &burn]);
    assert_eq!(code, 0);
    let bytes = fs::read(&replay).unwrap();
    let run = kepler_replay::Replay::<kepler_replay::ugas::Input>::from_bytes(&bytes).unwrap();
    let hash = format!("{:016x}", run.hashes.last().unwrap());
    assert_eq!(
        found,
        json!({"same": true, "ticks": [0, 1200], "snapshots": 3, "hash": hash, "origin": null})
    );
}

/// The drone casts at tick 12, and again too early. The rover is shielded from tick 60 on.
fn contest() -> Value {
    let cast = json!({"set": {"cast": {"ability": "GA_Spark", "by": "drone", "at": "rover"}}});
    json!({
        "seed": 7,
        "scene": {
            "effects": [
                {"name": "GE_Damage", "modifiers": [
                    {"attribute": "Health", "operation": "add", "value": -25}]},
                {"name": "GE_Cost", "modifiers": [
                    {"attribute": "Power", "operation": "add", "value": -10}]},
                {"name": "GE_Cooldown", "duration": {"seconds": 1},
                 "granted_tags": ["Cooldown.Spark"]},
                {"name": "GE_Shield", "duration": "infinite", "modifiers": [
                    {"attribute": "Health", "operation": "multiply", "value": 1.5, "channel": "Buff"},
                    {"attribute": "Health", "operation": "add", "value": 20}]},
                {"name": "GE_Vast", "duration": "infinite", "modifiers": [
                    {"attribute": "Power", "operation": "add", "value": 1e308},
                    {"attribute": "Power", "operation": "multiply", "value": 10}]}
            ],
            "abilities": [{"name": "GA_Spark", "cost": "GE_Cost", "cooldown": "GE_Cooldown",
                           "tasks": [{"wait": 0.5}, {"apply_to_target": "GE_Damage"}]}],
            "controllers": [{"name": "GC_Unit", "abilities": ["GA_Spark"], "attributes": [
                {"name": "Health", "base": 100, "min": 0, "max": 120},
                {"name": "Power", "base": 5, "min": 0}]},
                {"name": "GC_Drone", "abilities": ["GA_Spark"], "attributes": [
                {"name": "Power", "base": 25, "min": 0}]}],
            "entities": [{"name": "rover", "controller": "GC_Unit"},
                         {"name": "drone", "controller": "GC_Drone"}]
        },
        "steps": [
            {"advance": 12}, cast, {"advance": 38}, cast, {"advance": 10},
            {"set": {"apply": {"effect": "GE_Shield", "to": "rover", "level": 2}}},
            {"set": {"apply": {"effect": "GE_Vast", "to": "rover"}}},
            {"advance": 20}
        ]
    })
}

#[test]
fn why_names_the_input_behind_a_value() {
    let folder = Folder::new();
    let script = folder.write("contest.json", &contest());
    let (code, out, err) = kepler(&["play", "--script", &script]);
    assert_eq!((code, err.as_str()), (0, ""));
    let refused = "@50 step 4: UGAS refused it: the ability is on cooldown\n";
    assert!(out.starts_with(refused), "{out}");
    let replay = folder.path("contest.replay");

    let ask = [
        "replay",
        "why",
        &replay,
        "rover.Health",
        "@60",
        "--script",
        &script,
    ];
    let (code, out, err) = kepler(&ask);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(
        out,
        "rover.Health is 120 at tick 60\n\
         base value 75, from 100 at tick 0:\n  \
         tick 43: -25 from GE_Damage, applied by GA_Spark of drone, cast at tick 12 by an \
         input -> 75\n\
         active modifiers, in the order they count:\n  \
         +20 from GE_Shield level 2, applied at tick 60 by an input -> 95\n  \
         x1.5 in channel Buff from GE_Shield level 2, applied at tick 60 by an input -> 142.5\n\
         held at the maximum 120\n"
    );

    let (code, answer) = answer(&ask);
    assert_eq!(code, 0);
    let shield = json!({
        "effect": "GE_Shield", "level": 2, "tick": 60, "after": null, "cast": null,
        "cause": "input", "source": null,
        "input": {"tick": 60,
                  "input": {"apply": {"effect": "GE_Shield", "to": "rover", "level": 2}}}
    });
    assert_eq!(
        answer,
        json!({
            "entity": "rover", "attribute": "Health", "tick": 60, "value": 120.0,
            "base": {
                "since": 0, "start": 100.0, "earlier": 0, "idle": 0, "value": 75.0,
                "changes": [{
                    "tick": 43, "from": 100.0, "to": 75.0, "clampedFirst": null, "clamped": null,
                    "parts": [{"operation": "add", "value": -25.0}],
                    "by": {
                        "effect": "GE_Damage", "level": 1, "tick": 43, "after": null,
                        "cast": {"ability": "GA_Spark", "owner": "drone", "tick": 12},
                        "cause": "input", "source": null,
                        "input": {"tick": 12, "input": {"cast": {
                            "ability": "GA_Spark", "by": "drone", "at": "rover"}}}
                    }
                }]
            },
            "modifiers": [
                {"operation": "add", "value": 20.0, "channel": null, "counts": true, "to": 95.0,
                 "by": shield},
                {"operation": "multiply", "value": 1.5, "channel": "Buff", "counts": true,
                 "to": 142.5, "by": shield}
            ],
            "clamped": {"bound": "max", "to": 120.0, "attribute": null},
            "origin": null
        })
    );
}

#[test]
fn why_counts_what_it_leaves_out_and_survives_an_infinity() {
    let folder = Folder::new();
    let (script, replay) = recorded(&folder, "contest", &contest());
    let ask = |more: &[&str]| {
        let ask = ["replay", "why", &replay, "--script", &script];
        answer(&[&ask[..], more].concat()).1
    };
    let short = ask(&["drone.Power", "@60", "--changes", "0"]);
    assert_eq!(short["base"]["earlier"], 1);
    assert_eq!(short["base"]["changes"], json!([]));
    let vast = ask(&["rover.Power", "@60"]);
    assert_eq!(vast["value"], "inf");
    assert_eq!(vast["modifiers"][1]["to"], "inf");
}

#[test]
fn why_on_a_branch_says_where_it_begins() {
    let folder = Folder::new();
    let (script, replay) = recorded(&folder, "contest", &contest());
    let args = [
        "replay", "branch", &replay, "@20", "--script", &script, "--scene", &script,
    ];
    assert_eq!(kepler(&args).0, 0);
    let branch = folder.path("contest@20.replay");
    let ask = [
        "replay",
        "why",
        &branch,
        "rover.Health",
        "@50",
        "--script",
        &script,
    ];
    let (code, out, _) = kepler(&ask);
    assert_eq!(code, 0);
    assert!(
        out.contains("cast before the replay begins -> 75\n"),
        "{out}"
    );
    assert!(
        out.contains("\nthe replay begins at tick 20: ask run "),
        "{out}"
    );
    let (_, answer) = answer(&ask);
    let by = &answer["base"]["changes"][0]["by"];
    assert_eq!(
        (&by["cause"], &by["input"]),
        (&json!("before"), &json!(null))
    );
    assert_eq!(answer["origin"]["tick"], 20);
}

#[test]
fn why_refuses_what_it_cannot_answer() {
    let folder = Folder::new();
    let (script, replay) = recorded(&folder, "contest", &contest());
    let replay = replay.as_str();
    let ask = |args: &[&str]| {
        let (code, out, err) = kepler(&[&["replay", "why"], args].concat());
        assert_eq!(out, "", "{args:?}");
        (code, err.lines().next().unwrap().to_owned())
    };
    let script_args = ["--script", &script];
    let with = |args: &[&str]| ask(&[args, &script_args[..]].concat());
    for (args, why) in [
        (&[][..], "say which replay to ask"),
        (
            &[replay],
            "say which value to explain, such as crate.Health",
        ),
        (&[replay, "rover.Health"], "say at which tick, such as @120"),
        (
            &[replay, "rover.Health", "60"],
            "`60` is no tick: write it as @120",
        ),
        (&[replay, "ada.Health", "@60"], "no entity is named `ada`"),
        (
            &[replay, "rover.Health", "@81"],
            "the run has no tick 81: it goes from tick 0 to 80",
        ),
    ] {
        assert_eq!(with(args), (2, why.to_owned()), "{args:?}");
    }
    let (code, _) = with(&[replay, "rover.Health", "@60", "--changes", "few"]);
    assert_eq!(code, 2);
    let (code, why) = ask(&[replay, "rover.Health", "@60"]);
    assert_eq!(code, 2);
    assert_eq!(why, "say which script has the scene, with --script");
    // Only `why` counts changes.
    let check = [
        "replay",
        "check",
        replay,
        "--script",
        &script,
        "--changes",
        "3",
    ];
    assert_eq!(kepler(&check).0, 2);

    let mut other = contest();
    other["scene"]["effects"][0]["modifiers"][0]["value"] = json!(-20);
    let other = folder.write("other.json", &other);
    let (code, why) = ask(&[replay, "rover.Health", "@60", "--script", &other]);
    assert_eq!(code, 1);
    assert!(
        why.contains("the replay was recorded with content"),
        "{why}"
    );
}

/// The hashes that clients restored from a server, against the server's replay (#829).
#[test]
fn check_compares_the_hashes_of_clients() {
    let folder = Folder::new();
    let (burn, replay) = recorded(&folder, "burn", &script(5.0, 70.0));
    let (_, out, _) = kepler(&["replay", "check", &replay, "--script", &burn]);
    let end = out.split(", state hash ").nth(1).unwrap();
    let end = end.split(' ').next().unwrap().to_owned();
    let header = "# kepler-player: the state hash of each tick restored from the server\n";
    let write = |file: &str, lines: &str| {
        let path = folder.path(file);
        fs::write(&path, format!("{header}{lines}")).unwrap();
        path
    };

    // No input came at the last tick, so its hash is the one that a client restores.
    let same = write("same.hashes", &format!("1200 {end}\n"));
    let args = [
        "replay", "check", &replay, "--script", &burn, "--hashes", &same,
    ];
    let (code, out, err) = kepler(&args);
    assert_eq!((code, err.as_str()), (0, ""));
    assert!(out.ends_with(&format!(
        "{same}: the server's hashes at each of the 1 ticks it restored\n\
         each of the 1 clients has the server's hashes\n"
    )));

    let other = write(
        "other.hashes",
        &format!("1200 {end}\n1199 0000000000000001\n"),
    );
    let later = write("later.hashes", "1300 0000000000000001\n");
    let empty = write("empty.hashes", "");
    let args = [
        "replay", "check", &replay, "--script", &burn, "--hashes", &same, &other, &later, &empty,
    ];
    let (code, out, _) = kepler(&args);
    assert_eq!(code, 1, "{out}");
    let lines: Vec<&str> = out.lines().skip(2).collect();
    let server =
        format!("{other}: differs first at tick 1199, with the state hash 0000000000000001");
    assert!(lines[0].starts_with(&server), "{out}");
    assert!(lines[0].contains(", and the server's run has "), "{out}");
    assert_eq!(
        lines[1..],
        [
            format!(
                "{later}: differs first at tick 1300, which the server's run doesn't have: it ends at tick 1200"
            ),
            format!("{empty}: no hashes, so nothing to compare"),
            "3 of the 4 clients differ from the server".to_owned(),
        ]
    );

    let (code, json) = answer(&[
        "replay", "check", &replay, "--script", &burn, "--hashes", &later,
    ]);
    assert_eq!(code, 1);
    assert_eq!(json["same"], false);
    assert_eq!(
        json["clients"],
        json!([{
            "file": later,
            "same": false,
            "restored": 1,
            "differs": {"tick": 1300, "client": "0000000000000001", "server": null},
        }])
    );

    let bad = write("bad.hashes", "12 zz\n");
    let (code, _, err) = kepler(&[
        "replay", "check", &replay, "--script", &burn, "--hashes", &bad,
    ]);
    assert_eq!(code, 1);
    assert_eq!(
        err,
        format!("{bad}: line 2: a line has a tick and a state hash in hex, such as `120 00ab…`\n")
    );
    // A branch never ran on a server.
    let args = [
        "replay", "branch", &replay, "@40", "--script", &burn, "--scene", &burn,
    ];
    assert_eq!(kepler(&args).0, 0);
    let branch = folder.path("burn@40.replay");
    let (code, _, err) = kepler(&[
        "replay", "check", &branch, "--script", &burn, "--hashes", &same,
    ]);
    assert_eq!(code, 2);
    assert!(err.starts_with("a branch had no clients"), "{err}");
    let gone = folder.path("gone.hashes");
    let (code, _, err) = kepler(&[
        "replay", "check", &replay, "--script", &burn, "--hashes", &gone,
    ]);
    assert_eq!(code, 1);
    assert!(err.starts_with(&format!("{gone}: ")), "{err}");
}
