//! Runs `update` on a real repository, with a small program in place of GitHub's.
#![cfg(unix)]

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

/// Notes each call that writes, for `pipeline sync`.
const GH: &str = r#"#!/bin/sh
case "$*" in
  *merged*) cat "$MERGED" ;;
  "pr list"*) cat "$PRS" ;;
  "api --paginate repos/"*"/issues?state=open"*) ;;
  "pr edit"*|"pr comment"*) echo "$*" >> "$(dirname "$PRS")/gh-writes" ;;
esac
"#;

/// In place of `cargo xtask`, which the fixture doesn't have. It notes where and how it ran, and
/// fails while the file `coverage-fails` is there.
const XTASK: &str = r#"#!/bin/sh
root=$(dirname "$(dirname "$0")")
echo "$*" >> "$root/xtask-runs"
test ! -e "$root/coverage-fails"
"#;

fn git(folder: &Path, args: &[&str]) -> String {
    let mut git = Command::new("git");
    // `update` must not race with maintenance that this started either.
    git.args(["-c", "maintenance.auto=false", "-C"])
        .arg(folder)
        .args(args);
    identify(&mut git);
    let out = git.output().unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn identify(command: &mut Command) {
    for who in ["AUTHOR", "COMMITTER"] {
        command.env(format!("GIT_{who}_NAME"), "a");
        command.env(format!("GIT_{who}_EMAIL"), "a@localhost");
    }
    command.env("GIT_CONFIG_COUNT", "1");
    command.env("GIT_CONFIG_KEY_0", "commit.gpgsign");
    command.env("GIT_CONFIG_VALUE_0", "false");
}

/// A workspace whose crates need no others, so that cargo needs no network.
struct Fixture {
    root: PathBuf,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("update-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        common::program(&root.join("bin/gh"), GH);
        common::program(&root.join("bin/cargo-fake-xtask"), XTASK);
        let bare = ["init", "--quiet", "--bare", "-b", "main", "origin"];
        git(&root, &bare);
        git(&root, &["init", "--quiet", "-b", "main", "work"]);
        let fixture = Self { root };
        let work = fixture.work();
        git(&work, &["remote", "add", "origin", "../origin"]);
        fs::write(work.join(".gitignore"), "/target\n").unwrap();
        // Nearer than the alias of this repo, which a build folder inside it would find.
        fs::create_dir_all(work.join(".cargo")).unwrap();
        fs::write(
            work.join(".cargo/config.toml"),
            "[alias]\nxtask = \"fake-xtask\"\n",
        )
        .unwrap();
        fs::write(work.join("page"), "one\n").unwrap();
        let manifest = "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\na = { path = \"crates/a\" }\n";
        fs::write(work.join("Cargo.toml"), manifest).unwrap();
        fixture.add_crate("a");
        fixture.commit("main");
        fixture
    }

    fn work(&self) -> PathBuf {
        self.root.join("work")
    }

    /// Adds a crate, also to the manifest and the lock file.
    fn add_crate(&self, name: &str) {
        let folder = self.work().join("crates").join(name);
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("src/lib.rs"), "pub fn a() {}\n").unwrap();
        let text = format!("[package]\nname = \"{name}\"\nedition = \"2024\"\n");
        fs::write(folder.join("Cargo.toml"), text).unwrap();
        let manifest = self.work().join("Cargo.toml");
        let mut text = fs::read_to_string(&manifest).unwrap();
        let line = format!("{name} = {{ path = \"crates/{name}\" }}\n");
        if !text.contains(&line) {
            text += &line;
        }
        fs::write(manifest, text).unwrap();
        let lock = Command::new("cargo")
            .args(["generate-lockfile", "--offline", "--quiet"])
            .current_dir(self.work())
            .status();
        assert!(lock.unwrap().success());
    }

    /// Commits all, and pushes it as this branch.
    fn commit(&self, branch: &str) -> String {
        let work = self.work();
        git(&work, &["add", "."]);
        git(&work, &["commit", "--quiet", "--allow-empty", "-m", "a"]);
        let to = format!("HEAD:refs/heads/{branch}");
        git(&work, &["push", "--quiet", "origin", &to]);
        self.at(branch)
    }

    fn go_to(&self, commit: &str) {
        git(&self.work(), &["checkout", "--quiet", "--detach", commit]);
    }

    /// The commit of a branch on GitHub.
    fn at(&self, branch: &str) -> String {
        git(&self.root.join("origin"), &["rev-parse", branch])
    }

    fn show(&self, branch: &str, file: &str) -> String {
        let spec = format!("{branch}:{file}");
        git(&self.root.join("origin"), &["show", &spec])
    }

    fn has(&self, branch: &str, commit: &str) -> bool {
        let args = ["merge-base", "--is-ancestor", commit, branch];
        let origin = self.root.join("origin");
        let git = Command::new("git")
            .arg("-C")
            .arg(origin)
            .args(args)
            .status();
        git.unwrap().success()
    }

    /// `prs` are the numbers of open PRs, with the one that each needs. PR 1 has the branch `b1`.
    fn update(&self, target: &str, prs: &[(u64, Option<u64>)]) -> Output {
        self.update_after(target, prs, &[])
    }

    /// `squashed` are PRs that merged: the number, the last head and the commit on `main`.
    fn update_after(
        &self,
        target: &str,
        prs: &[(u64, Option<u64>)],
        squashed: &[(u64, &str, &str)],
    ) -> Output {
        self.xtask(&["update", target], prs, squashed, &[])
    }

    /// Runs `cargo xtask` with these arguments and variables, GitHub faked as for `update`.
    fn xtask(
        &self,
        args: &[&str],
        prs: &[(u64, Option<u64>)],
        squashed: &[(u64, &str, &str)],
        vars: &[(&str, &str)],
    ) -> Output {
        let prs: Vec<String> = prs
            .iter()
            .map(|(number, needs)| {
                let body = needs.map_or(String::new(), |n| format!("Depends on #{n}"));
                format!(
                    r#"{{"number":{number},"headRefName":"b{number}","headRefOid":"h{number}","baseRefName":"main","body":"{body}","isCrossRepository":false}}"#
                )
            })
            .collect();
        let file = self.root.join("prs");
        fs::write(&file, format!("[{}]", prs.join(","))).unwrap();
        let merged: Vec<String> = squashed
            .iter()
            .map(|(number, head, merged)| {
                format!(r#"{{"number":{number},"headRefOid":"{head}","mergeCommit":{{"oid":"{merged}"}}}}"#)
            })
            .collect();
        let merged_file = self.root.join("merged");
        fs::write(&merged_file, format!("[{}]", merged.join(","))).unwrap();
        let path = std::env::var("PATH").unwrap();
        let bin = self.root.join("bin");
        let mut update = Command::new(env!("CARGO_BIN_EXE_xtask"));
        update
            .args(args)
            .envs(vars.iter().copied())
            .env("GITHUB_REPOSITORY", "o/r")
            .current_dir(self.work())
            .env("PATH", format!("{}:{path}", bin.display()))
            .env("CARGO_TARGET_DIR", self.root.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .env("PRS", file)
            .env("MERGED", merged_file)
            // The gate measures the coverage of these tests with its flags and a wrapper around
            // rustc. The Clippy that `update` runs on the fixture would get them too, around
            // clippy-driver, and fail.
            .env_remove("RUSTFLAGS")
            .env_remove("CARGO_ENCODED_RUSTFLAGS")
            .env_remove("RUSTC_WRAPPER")
            .env_remove("RUSTC_WORKSPACE_WRAPPER");
        identify(&mut update);
        let out = update.output().unwrap();
        // It cleans up, also if it stops.
        let checkouts = git(&self.work(), &["worktree", "list"]);
        assert_eq!(checkouts.lines().count(), 1, "{checkouts}");
        out
    }
}

fn assert_stops(out: &Output, why: &str) {
    assert!(!out.status.success(), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(said.contains(why), "{said}");
}

/// Whether the lock file of a branch is what cargo wants.
fn is_locked(fixture: &Fixture, branch: &str) -> bool {
    fixture.go_to(&fixture.at(branch));
    let metadata = Command::new("cargo")
        .args(["metadata", "--locked", "--offline", "--format-version=1"])
        .current_dir(fixture.work())
        .output();
    metadata.unwrap().status.success()
}

#[test]
fn crates_of_both_sides_stay() {
    let fixture = Fixture::new("crates");
    let base = fixture.at("main");
    fixture.add_crate("b");
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fixture.add_crate("c");
    let main = fixture.commit("main");

    let trace = fixture.root.join("trace");
    let vars = [("GIT_TRACE2", trace.to_str().unwrap())];
    let out = fixture.xtask(&["update", "1"], &[(1, None)], &[], &vars);
    assert!(out.status.success(), "{out:?}");
    // Maintenance in the background could prune the checkout of a later run while git makes it.
    // Only the push to the bare repository may start it, over there.
    let trace = fs::read_to_string(trace).unwrap();
    let started: Vec<&str> = trace
        .lines()
        .filter(|line| line.contains("cmd_name maintenance") && !line.contains("receive-pack"))
        .collect();
    assert!(started.is_empty(), "{started:?}");
    assert!(fixture.has("b1", &main) && fixture.has("b1", &before));
    assert_eq!(fixture.at("main"), main);
    let manifest = fixture.show("b1", "Cargo.toml");
    assert!(
        manifest.contains("\nb = ") && manifest.contains("\nc = "),
        "{manifest}"
    );
    assert!(is_locked(&fixture, "b1"));
    // CI measures coverage on the pushed merge: on a slow machine it took half an hour.
    assert!(!fixture.root.join("xtask-runs").exists());

    // There is nothing left to do.
    let after = fixture.at("b1");
    let out = fixture.update("b1", &[(1, None)]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fixture.at("b1"), after);
}

#[test]
fn a_conflict_only_in_the_lock_file_is_settled() {
    let fixture = Fixture::new("lock");
    let work = fixture.work();
    let base = fixture.at("main");
    let manifest = fs::read_to_string(work.join("Cargo.toml")).unwrap();
    for (name, branch) in [("b", "b1"), ("c", "main")] {
        fixture.go_to(&base);
        fixture.add_crate(name);
        fs::write(work.join("Cargo.toml"), &manifest).unwrap();
        fixture.commit(branch);
    }
    let out = fixture.update("b1", &[]);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b1", &fixture.at("main")));
    assert!(is_locked(&fixture, "b1"));
}

#[test]
fn another_conflict_stops_with_the_files() {
    let fixture = Fixture::new("conflict");
    let base = fixture.at("main");
    let page = fixture.work().join("page");
    fixture.add_crate("b");
    fs::write(&page, "two\n").unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fixture.add_crate("c");
    fs::write(&page, "three\n").unwrap();
    fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert_stops(&out, "nothing was pushed:\n  page\n");
    assert_eq!(fixture.at("b1"), before);
}

#[test]
fn a_marker_that_somebody_committed_stops_it() {
    let fixture = Fixture::new("marker");
    let base = fixture.at("main");
    let marker = format!("{} HEAD\n", "<".repeat(7));
    fs::write(fixture.work().join("notes"), marker).unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fs::write(fixture.work().join("new"), "").unwrap();
    fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert_stops(&out, "HEAD:notes");
    assert_eq!(fixture.at("b1"), before);
}

#[test]
fn a_stack_is_updated_from_the_bottom_up_or_not_at_all() {
    let fixture = Fixture::new("stack");
    let base = fixture.at("main");
    let page = fixture.work().join("page");
    fixture.add_crate("b");
    let lower = fixture.commit("b1");
    fixture.add_crate("c");
    let upper = fixture.commit("b2");
    // The lower one went on.
    fixture.go_to(&lower);
    fs::write(fixture.work().join("fix"), "").unwrap();
    let lower = fixture.commit("b1");
    fixture.go_to(&base);
    fixture.add_crate("d");
    let main = fixture.commit("main");
    let prs = [(1, None), (2, Some(1))];

    // The upper one can't merge, so the lower one stays too.
    fixture.go_to(&upper);
    fs::write(&page, "two\n").unwrap();
    let stuck = fixture.commit("b2");
    fixture.go_to(&main);
    fs::write(&page, "three\n").unwrap();
    fixture.commit("main");
    let out = fixture.update("2", &prs);
    assert_stops(&out, "b2 conflicts with b1");
    assert_eq!([fixture.at("b1"), fixture.at("b2")], [lower, stuck.clone()]);

    fixture.go_to(&stuck);
    fs::write(&page, "one\n").unwrap();
    fixture.commit("b2");
    let out = fixture.update("2", &prs);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b1", &fixture.at("main")));
    assert!(fixture.has("b2", &fixture.at("b1")));
    assert!(is_locked(&fixture, "b1") && is_locked(&fixture, "b2"));
}

#[test]
fn a_stack_goes_on_after_the_pr_below_squashed() {
    let fixture = Fixture::new("squashed");
    let base = fixture.at("main");
    let page = fixture.work().join("page");
    fs::write(&page, "two\n").unwrap();
    let head = fixture.commit("b1");
    fs::write(&page, "TWO\n").unwrap();
    let before = fixture.commit("b2");
    // GitHub squashes #1, and `main` goes on.
    fixture.go_to(&base);
    fs::write(&page, "two\n").unwrap();
    // Else it could be the same commit as the head, made in the same second.
    fs::write(fixture.work().join("squashed"), "").unwrap();
    let squash = fixture.commit("main");
    fs::write(fixture.work().join("new"), "").unwrap();
    let main = fixture.commit("main");

    // Without #1, the branch's side is no more right than `main`'s.
    let out = fixture.update("2", &[(2, Some(1))]);
    assert_stops(&out, "nothing was pushed:\n  page\n");
    assert_eq!(fixture.at("b2"), before);

    let out = fixture.update_after("2", &[(2, Some(1))], &[(1, &head, &squash)]);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b2", &main) && fixture.has("b2", &before));
    assert_eq!(fixture.show("b2", "page"), "TWO");
}

#[test]
fn a_merge_that_does_not_build_is_not_pushed() {
    let fixture = Fixture::new("build");
    let code = fixture.work().join("crates/a/src/lib.rs");
    fs::write(
        &code,
        "pub fn f() {}\n\n// Apart, so that git\n// merges both sides.\n\npub fn g() {}\n",
    )
    .unwrap();
    let base = fixture.commit("main");
    fs::write(&code, "pub fn f() {}\n\n// Apart, so that git\n// merges both sides.\n\npub fn g() {\n    f();\n}\n").unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fs::write(
        &code,
        "pub fn h() {}\n\n// Apart, so that git\n// merges both sides.\n\npub fn g() {}\n",
    )
    .unwrap();
    fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert_stops(&out, "b1 fails Clippy after the merge, nothing was pushed");
    assert_eq!(fixture.at("b1"), before);
}

/// Somebody pushes while it works: git's hook moves the branch right before the push.
#[test]
fn a_branch_that_moved_is_not_overwritten() {
    let fixture = Fixture::new("moved");
    let base = fixture.at("main");
    fs::write(fixture.work().join("mine"), "").unwrap();
    let before = fixture.commit("b1");
    fs::write(fixture.work().join("later"), "").unwrap();
    let moved = fixture.commit("other");
    fixture.go_to(&base);
    fs::write(fixture.work().join("new"), "").unwrap();
    fixture.commit("main");
    // `--git-dir` wins over the variables that git sets for a hook.
    let origin = fixture.root.join("origin");
    let hook = format!(
        "#!/bin/sh\ngit --git-dir='{}' update-ref refs/heads/b1 {moved} {before}\n",
        origin.display()
    );
    common::program(&fixture.work().join(".git/hooks/pre-push"), &hook);

    let out = fixture.update("1", &[(1, None)]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(fixture.at("b1"), moved);
}

/// Its coverage would drop in CI, after the push. Only `--coverage` measures it before.
#[test]
fn a_merge_that_fails_coverage_is_not_pushed_with_the_flag() {
    let fixture = Fixture::new("coverage");
    let base = fixture.at("main");
    fixture.add_crate("b");
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fixture.add_crate("c");
    fixture.commit("main");
    fs::write(fixture.root.join("coverage-fails"), "").unwrap();

    let prs = [(1, None)];
    let out = fixture.xtask(&["update", "--coverage", "1"], &prs, &[], &[]);
    assert_stops(
        &out,
        "b1 fails the tests or coverage after the merge, nothing was pushed",
    );
    assert_eq!(fixture.at("b1"), before);
    let runs = fs::read_to_string(fixture.root.join("xtask-runs")).unwrap();
    assert_eq!(runs, "fake-xtask coverage --like-ci\n");

    let out = fixture.update("1", &prs);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b1", &before) && fixture.has("b1", &fixture.at("main")));
}

/// CI would fail on the format first.
#[test]
fn a_merge_that_fails_rustfmt_is_not_pushed() {
    let fixture = Fixture::new("format");
    let base = fixture.at("main");
    fs::write(fixture.work().join("mine"), "").unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    let code = fixture.work().join("crates/a/src/lib.rs");
    fs::write(code, "pub fn f( ) {}\n").unwrap();
    fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert_stops(&out, "b1 fails rustfmt after the merge, nothing was pushed");
    assert_stops(&out, "crates/a/src/lib.rs");
    assert_eq!(fixture.at("b1"), before);
}

/// Clippy checks only the crates that the merge changed. A warning that the branch had before
/// is for CI to report, not a reason to hold the merge.
#[test]
fn clippy_checks_only_what_the_merge_changed() {
    let fixture = Fixture::new("narrow");
    fixture.add_crate("b");
    let base = fixture.commit("main");
    let code = fixture.work().join("crates/b/src/lib.rs");
    fs::write(code, "pub fn f() {\n    let x = 1;\n}\n").unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fs::write(
        fixture.work().join("crates/a/src/lib.rs"),
        "pub fn g() {}\n",
    )
    .unwrap();
    let main = fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b1", &before) && fixture.has("b1", &main));
}

/// Git merges it without a conflict, but a match arm of the branch can't be reached any more.
#[test]
fn a_merge_that_fails_clippy_is_not_pushed() {
    let fixture = Fixture::new("clippy");
    let src = fixture.work().join("crates/a/src");
    fs::write(src.join("lib.rs"), "pub mod kind;\npub mod name;\n").unwrap();
    fs::write(src.join("kind.rs"), "pub enum Kind {\n    A,\n    B,\n}\n").unwrap();
    fs::write(src.join("name.rs"), "").unwrap();
    let base = fixture.commit("main");
    let name = "use crate::kind::Kind;\n\npub fn name(kind: &Kind) -> u8 {\n    match kind {\n        Kind::A => 1,\n        _ => 2,\n    }\n}\n";
    fs::write(src.join("name.rs"), name).unwrap();
    let before = fixture.commit("b1");
    fixture.go_to(&base);
    fs::write(src.join("kind.rs"), "pub enum Kind {\n    A,\n}\n").unwrap();
    fixture.commit("main");

    let out = fixture.update("1", &[(1, None)]);
    assert_stops(&out, "b1 fails Clippy after the merge, nothing was pushed");
    assert_stops(&out, "crates/a/src/name.rs:6");
    assert_eq!(fixture.at("b1"), before);
}

/// `pipeline sync` pushes a clean merge without running Clippy or the tests: CI checks the new
/// head. A conflict gets the label and a comment naming the files, and nothing is pushed.
#[test]
fn sync_merges_what_is_clean_and_labels_the_rest() {
    let fixture = Fixture::new("sync");
    let base = fixture.at("main");
    let page = fixture.work().join("page");
    fixture.add_crate("b");
    let clean = fixture.commit("b1");
    fixture.go_to(&base);
    fs::write(&page, "two\n").unwrap();
    let stuck = fixture.commit("b2");
    fixture.go_to(&base);
    fixture.add_crate("c");
    fs::write(&page, "three\n").unwrap();
    let main = fixture.commit("main");
    let prs = [(1, None), (2, None)];
    let sync = ["pipeline", "sync"];

    // Without the bot token, a push would start no CI: nothing is pushed.
    let out = fixture.xtask(&sync, &prs, &[], &[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        [fixture.at("b1"), fixture.at("b2")],
        [clean.clone(), stuck.clone()]
    );

    let out = fixture.xtask(&sync, &prs, &[], &[("KEPLER_PUSH", "true")]);
    assert!(out.status.success(), "{out:?}");
    assert!(fixture.has("b1", &main) && fixture.has("b1", &clean));
    assert!(is_locked(&fixture, "b1"));
    assert_eq!(fixture.at("b2"), stuck);
    assert!(!fixture.root.join("xtask-runs").exists());
    let writes = fs::read_to_string(fixture.root.join("gh-writes")).unwrap();
    let writes: Vec<&str> = writes.lines().collect();
    assert_eq!(writes[0], "pr edit 2 --repo o/r --add-label needs-merge");
    assert!(
        writes[1].starts_with("pr comment 2 --repo o/r --body <!-- kepler-needs-merge h2 -->"),
        "{writes:?}"
    );
    assert!(writes.contains(&"- `page`"), "{writes:?}");
}
