//! `kepler play` records a run, and `kepler replay check` plays it again.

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
            "controllers": [{"name": "GC_Hero", "attributes": [{"name": "Health", "base": 100.0}]}],
            "entities": [{"name": "hero", "controller": "GC_Hero"}]
        },
        "steps": [
            {"set": {"apply": {"effect": "GE_Burn", "to": "hero"}}},
            {"advance": 1200},
            {"observe": "hero.Health", "expect": expect}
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
        format!("@1200 hero.Health = 70\nrecorded 1200 ticks in {replay}\n")
    );

    let (code, out, err) = kepler(&["replay", "check", &replay, "--script", &burn]);
    assert_eq!((code, err.as_str()), (0, ""));
    assert_eq!(out, "the run is the same: 1200 ticks, 3 snapshots\n");
}

#[test]
fn a_wrong_value_fails_and_still_records() {
    let folder = Folder::new();
    let burn = folder.write("burn.json", &script(5.0, 80.0));
    let out = folder.path("elsewhere.replay");
    let (code, stdout, _) = kepler(&["play", "--script", &burn, "--out", &out]);
    assert_eq!(code, 1);
    assert!(stdout.starts_with("@1200 hero.Health = 70, expected 80\n"));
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
    let folder = Folder::new();
    let missing = folder.path("missing.json");
    for (args, why) in [
        (
            &["play"][..],
            "say which script to play with --script <file>",
        ),
        (&["play", "--loud"], "invalid option '--loud'"),
        (&["replay", "check"], "say which replay to check"),
        (
            &["replay", "check", "a.replay"],
            "say which script has the scene, with --script",
        ),
        (&["replay", "undo"], "there is no command `undo`"),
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
