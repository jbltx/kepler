//! Runs the train's last job on a real repository, with a small program in place of GitHub's.
#![cfg(unix)]

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Answers like `gh` for one ready PR. `MOVES` says when somebody else changes `main`.
const GH: &str = r#"#!/bin/sh
echo "$*" >> "$LOG"
main() { git -C "$ORIGIN" rev-parse main; }
move() { git -C "$ORIGIN" update-ref refs/heads/main other; }
case "$1 $2" in
    "repo view") echo '{"nameWithOwner":"a/b","owner":{"login":"a"}}' ;;
    "pr list") echo "[{\"number\":1,\"title\":\"x\",\"body\":\"\",\"headRefOid\":\"$HEAD\",\"isDraft\":$DRAFT}]" ;;
    "pr create")
        if [ "$MOVES" = before ]; then move; fi
        echo https://github.com/a/b/pull/9 ;;
    "pr merge")
        if [ "$MOVES" = behind ]; then move; echo "the branch is behind" >&2; exit 1; fi
        if [ "$MOVES" = during ]; then move; fi
        tree=$(git -C "$ORIGIN" merge-tree --write-tree main "$COMMIT")
        merge=$(git -C "$ORIGIN" commit-tree -p "$(main)" -p "$COMMIT" -m merge "$tree")
        git -C "$ORIGIN" update-ref refs/heads/main "$merge"
        echo "$merge" > "$LOG.merge" ;;
    "pr view")
        if [ -e "$LOG.merge" ]; then echo "{\"state\":\"MERGED\",\"mergeCommit\":{\"oid\":\"$(cat "$LOG.merge")\"}}"
        elif [ "$(main)" = "$COMMIT" ]; then echo '{"state":"MERGED"}'
        else echo '{"state":"OPEN","mergeCommit":null}'; fi ;;
    "api "*check-runs*) echo '{"check_runs":[{"id":1,"conclusion":"success"}]}' ;;
    "api "*/status\?*) echo '{"statuses":[{"id":1,"context":"review","state":"success"}]}' ;;
    *) echo '{}' ;;
esac
"#;

/// The part of the ruleset that wants a PR.
const HOOK: &str = r#"#!/bin/sh
if [ "$1" = refs/heads/main ] && [ "$RULESET" = refuses ]; then echo "GH013" >&2; exit 1; fi
"#;

fn git(folder: &Path, args: &[&str]) -> String {
    let mut git = Command::new("git");
    git.arg("-C").arg(folder).args(args);
    for who in ["AUTHOR", "COMMITTER"] {
        git.env(format!("GIT_{who}_NAME"), "a");
        git.env(format!("GIT_{who}_EMAIL"), "a@localhost");
    }
    let out = git.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn program(path: &Path, text: &str) {
    fs::write(path, text).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

struct Fixture {
    root: PathBuf,
    base: String,
    other: String,
    head: String,
    /// `main` with the PR, which passed the gates.
    commit: String,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("land-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        git(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "origin"],
        );
        git(&root, &["init", "--quiet", "-b", "main", "work"]);
        program(&root.join("bin/gh"), GH);
        program(&root.join("origin/hooks/update"), HOOK);
        let work = root.join("work");
        let run = |args: &[&str]| git(&work, args);
        let commit = |name: &str| {
            fs::write(work.join(name), "").unwrap();
            run(&["add", "."]);
            run(&[
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "-m",
                name,
            ]);
            run(&["rev-parse", "HEAD"])
        };
        let base = commit("base");
        let head = commit("pr");
        let tree = format!("{head}^{{tree}}");
        let tested = run(&[
            "commit-tree",
            "-p",
            &base,
            "-p",
            &head,
            "-m",
            "train",
            &tree,
        ]);
        run(&["reset", "--quiet", "--hard", &base]);
        let other = commit("other");
        run(&["reset", "--quiet", "--hard", &base]);
        run(&["remote", "add", "origin", "../origin"]);
        run(&["push", "--quiet", "origin", "main"]);
        run(&[
            "push",
            "--quiet",
            "origin",
            &format!("{head}:refs/heads/pr"),
        ]);
        run(&[
            "push",
            "--quiet",
            "origin",
            &format!("{other}:refs/heads/other"),
        ]);
        run(&["update-ref", "refs/train/batch", &tested]);
        let range = format!("{base}..refs/train/batch");
        run(&["bundle", "create", "--quiet", "../bundle", &range]);
        Self {
            root,
            base,
            other,
            head,
            commit: tested,
        }
    }

    fn land(&self, vars: &[(&str, &str)]) -> Output {
        let path = std::env::var("PATH").unwrap();
        let batch = format!(
            r#"{{"base":"{}","commit":"{}","prs":[{{"number":1,"head":"{}"}}],"refused":[]}}"#,
            self.base, self.commit, self.head
        );
        Command::new(env!("CARGO_BIN_EXE_xtask"))
            .args(["train", "--land", "../bundle"])
            .current_dir(self.root.join("work"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            .env("BATCH", batch)
            .env("TEST_RESULT", "success")
            .env("ORIGIN", self.root.join("origin"))
            .env("LOG", self.root.join("log"))
            .env("HEAD", &self.head)
            .env("COMMIT", &self.commit)
            .envs([
                ("DRAFT", "false"),
                ("MOVES", "never"),
                ("RULESET", "accepts"),
            ])
            .envs(vars.iter().copied())
            .output()
            .unwrap()
    }

    fn main(&self) -> String {
        git(&self.root.join("origin"), &["rev-parse", "main"])
    }

    fn log(&self) -> String {
        fs::read_to_string(self.root.join("log")).unwrap()
    }

    /// Nothing landed, and the next train takes what is ready.
    fn assert_retries(&self, out: &Output, main: &str) {
        assert!(out.status.success(), "{out:?}");
        assert_eq!(self.main(), main);
        assert!(self.log().contains("workflow run train.yml"), "{out:?}");
        let branches = git(&self.root.join("origin"), &["branch", "--list", "train/*"]);
        assert_eq!(branches, "");
    }
}

#[test]
fn main_becomes_the_tested_commit() {
    let fixture = Fixture::new("push");
    let out = fixture.land(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fixture.main(), fixture.commit);
    let log = fixture.log();
    assert!(
        !log.contains("workflow run") && !log.contains("pr merge"),
        "{log}"
    );
}

#[test]
fn a_main_that_moves_is_left_alone() {
    for ruleset in ["accepts", "refuses"] {
        let fixture = Fixture::new(&format!("before-{ruleset}"));
        let out = fixture.land(&[("MOVES", "before"), ("RULESET", ruleset)]);
        fixture.assert_retries(&out, &fixture.other);
        let log = fixture.log();
        assert!(
            log.contains("pr close") && !log.contains("pr merge"),
            "{log}"
        );
    }
}

#[test]
fn a_main_that_moved_during_the_test_starts_a_new_train() {
    let fixture = Fixture::new("earlier");
    let moved = ["update-ref", "refs/heads/main", "other"];
    git(&fixture.root.join("origin"), &moved);
    fixture.assert_retries(&fixture.land(&[]), &fixture.other);
}

#[test]
fn a_pr_that_changed_starts_a_new_train() {
    let fixture = Fixture::new("changed");
    let out = fixture.land(&[("DRAFT", "true")]);
    fixture.assert_retries(&out, &fixture.base);
}

#[test]
fn github_merges_if_the_ruleset_refuses_the_push() {
    let fixture = Fixture::new("merge");
    let out = fixture.land(&[("RULESET", "refuses")]);
    assert!(out.status.success(), "{out:?}");
    let tree = |c: &str| {
        git(
            &fixture.root.join("origin"),
            &["rev-parse", &format!("{c}^{{tree}}")],
        )
    };
    assert_eq!(tree("main"), tree(&fixture.commit));
    assert!(!fixture.log().contains("workflow run"));
}

#[test]
fn a_merge_that_github_refuses_is_tried_again() {
    let fixture = Fixture::new("behind");
    let out = fixture.land(&[("RULESET", "refuses"), ("MOVES", "behind")]);
    fixture.assert_retries(&out, &fixture.other);
}

#[test]
fn an_untested_merge_fails_and_gets_the_gates() {
    let fixture = Fixture::new("during");
    let out = fixture.land(&[("RULESET", "refuses"), ("MOVES", "during")]);
    assert!(!out.status.success(), "{out:?}");
    let log = fixture.log();
    assert!(log.contains("workflow run ci.yml"), "{log}");
    assert!(!log.contains("description=merged"), "{log}");
}
