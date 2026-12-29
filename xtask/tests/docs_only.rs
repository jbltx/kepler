//! Runs `xtask/docs-only.sh`, which tells CI that a PR needs only the rules, on real repositories.
#![cfg(unix)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

fn git(folder: &Path, args: &[&str]) {
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(args);
    for who in ["AUTHOR", "COMMITTER"] {
        git.env(format!("GIT_{who}_NAME"), "a");
        git.env(format!("GIT_{who}_EMAIL"), "a@localhost");
    }
    git.env("GIT_CONFIG_COUNT", "1");
    git.env("GIT_CONFIG_KEY_0", "commit.gpgsign");
    git.env("GIT_CONFIG_VALUE_0", "false");
    let out = git.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
}

fn write(root: &Path, file: &str, text: &str) {
    let path = root.join(file);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A repository with a commit of code and docs, then one commit that runs `change` in a shell.
/// Returns what the script says about that last commit.
fn judge(name: &str, change: &str) -> String {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("docs-only-{name}"));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    git(&root, &["init", "--quiet", "-b", "main"]);
    for file in [
        "crates/a/src/lib.rs",
        "docs/plan.md",
        "README.md",
        ".changeset/old.md",
    ] {
        write(&root, file, "1\n");
    }
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "-m", "start"]);
    let run = Command::new("sh")
        .arg("-c")
        .arg(change)
        .current_dir(&root)
        .status();
    assert!(run.unwrap().success(), "{name}: {change}");
    git(&root, &["add", "-A"]);
    git(&root, &["commit", "--quiet", "--allow-empty", "-m", name]);

    let script: PathBuf = [env!("CARGO_MANIFEST_DIR"), "docs-only.sh"]
        .iter()
        .collect();
    let out = Command::new("bash")
        .arg(script)
        .arg("HEAD^1")
        .current_dir(&root)
        .output()
        .unwrap();
    assert!(out.status.success(), "{name}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

#[test]
fn only_docs_skip_the_parts() {
    for (name, change) in [
        ("page", "echo 2 >docs/plan.md"),
        (
            "picture",
            "mkdir -p docs/screenshots/a; echo x >docs/screenshots/a/after.png",
        ),
        ("change-file", "echo x >.changeset/new.md"),
        ("root-markdown", "echo 2 >README.md; echo x >AGENTS.md"),
        ("removed-page", "rm docs/plan.md"),
        (
            "all-of-them",
            "echo 2 >docs/plan.md; echo x >.changeset/new.md; echo 2 >README.md",
        ),
    ] {
        assert_eq!(judge(name, change), "true", "{name}");
    }
}

#[test]
fn anything_else_runs_every_part() {
    for (name, change) in [
        ("code", "echo 2 >crates/a/src/lib.rs"),
        ("mixed", "echo 2 >docs/plan.md; echo 2 >crates/a/src/lib.rs"),
        ("removed-code", "rm crates/a/src/lib.rs"),
        // Without `--no-renames`, git would show only the new path.
        (
            "moved-into-docs",
            "mkdir -p docs/a; git mv crates/a/src/lib.rs docs/a/lib.rs",
        ),
        ("markdown-in-a-crate", "echo x >crates/a/README.md"),
        ("root-file", "echo x >Cargo.toml"),
        ("hidden-root-file", "echo x >.gitattributes"),
        ("not-markdown-in-changeset", "echo x >.changeset/a.rs"),
        ("folder-named-like-docs", "mkdir docsx; echo x >docsx/a.md"),
        ("nothing", "true"),
    ] {
        assert_eq!(judge(name, change), "false", "{name}");
    }
}

#[test]
fn a_base_that_is_not_there_fails() {
    let script: PathBuf = [env!("CARGO_MANIFEST_DIR"), "docs-only.sh"]
        .iter()
        .collect();
    let out = Command::new("bash")
        .arg(script)
        .arg("no-such-commit")
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .unwrap();
    assert!(!out.status.success(), "{out:?}");
    assert!(out.stdout.is_empty(), "{out:?}");
}
