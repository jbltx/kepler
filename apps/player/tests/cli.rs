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
