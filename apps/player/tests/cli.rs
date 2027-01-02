//! Runs the program itself, without a window or a graphics card.

use std::process::{Command, Output};

fn player(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_kepler-player"))
        .args(args)
        .output()
        .unwrap()
}

/// `web/run.mjs check` reads this.
#[test]
fn prints_one_hash_per_tick() {
    let hashes = |ticks| {
        let out = player(&["--bodies", "5", "--hashes", ticks]);
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    };
    let long = hashes("4");
    let lines: Vec<_> = long.lines().collect();
    assert_eq!(lines.len(), 4);
    for (i, line) in lines.iter().enumerate() {
        assert_eq!(line.len(), 16, "{line}");
        assert!(u64::from_str_radix(line, 16).is_ok(), "{line}");
        assert!(
            !lines[..i].contains(line),
            "bodies fall, so no state repeats"
        );
    }
    assert!(long.starts_with(&hashes("2")), "the same run again");
}

#[test]
fn help_is_no_error_and_a_wrong_option_is() {
    let help = player(&["--help"]);
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("--hashes"));
    let wrong = player(&["--hashes", "2", "--frames", "2"]);
    assert_eq!(wrong.status.code(), Some(2));
    assert!(wrong.stdout.is_empty());
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("--hashes draws no --frames"));
}

#[test]
fn a_replay_never_goes_over_another_file() {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("notes.txt");
    std::fs::write(&path, "my notes").unwrap();
    // It says so before it plays, so this needs no graphics card.
    let project = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("a-project");
    let replay = path.to_str().unwrap();
    let out = player(&[
        "--frames",
        "5",
        "--replay",
        replay,
        project.to_str().unwrap(),
    ]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("isn't a replay, so it is kept"));
    assert_eq!(std::fs::read(&path).unwrap(), b"my notes");
}

/// A folder to play is read before a window opens, so this needs no graphics card.
#[test]
fn a_folder_without_a_project_is_named() {
    let folder = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("no-project-here");
    let out = player(&["--frames", "5", folder.to_str().unwrap()]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("no-project-here"));
}

/// Without a project, the player says in one sentence what it needs.
#[test]
fn without_a_project_the_player_says_what_it_needs() {
    let out = player(&[]);
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert!(out.stdout.is_empty());
    let said = String::from_utf8_lossy(&out.stderr);
    assert_eq!(said.trim().lines().count(), 1, "{said}");
    assert!(said.contains("project.toml"), "{said}");
}
