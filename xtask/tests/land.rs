//! Runs the train's last job on a real repository, with a small program in place of GitHub's.
#![cfg(unix)]

mod common;

use std::{
    fs,
    os::unix::fs::MetadataExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use common::{copy_program, program};

/// Answers like `gh` for one ready PR. `MOVES` says when somebody else changes `main`, `NOW` and
/// `LATE` are the PR's commit before and after it closes, `STUCK` keeps it from closing,
/// `JAMMED` from opening again, `GAGGED` from getting a comment, and `MUTE` its commit from
/// getting a status. `BODY` is the PR's description and `LINKED` the issues GitHub says it closes.
/// `FORCED` drops `HEAD` from the PR's commits, and `NEEDER` is the commit of a PR #2 that needs it.
/// `NEEDER_TITLE` is the title of #2, and `NEEDER_BODY` ends its description. `NUMBER` lists the PR under another number.
/// `GATE` is the conclusion of the check `gate`, `NOTES` are its annotations, and `WORKFLOW`,
/// `EVENT` and `RUN_HEAD` describe the run that it comes from. `LABELLED` gives the PR the owner's
/// label, and `TOLD` is why a train refused it before. `REVIEW` is a comment on each PR, by
/// `REVIEWER`. `coordinator` set the status `review`, and `a` owns the repository.
const GH: &str = r#"#!/bin/sh
echo "$*" >> "$LOG"
state() { cat "$LOG.state" 2>/dev/null || echo open; }
case "$*" in
    *"--state closed"*)
        if [ "$(state)" = closed ]; then echo '[{"number":1,"headRefName":"pr"}]'; else echo '[]'; fi
        exit ;;
    *"--state merged"*)
        if [ ! -e "$LOG.merge" ]; then echo '[]'; exit; fi
        body=$(awk '{printf "%s%c%c", $0, 92, 110}' "$LOG.body")
        # `echo` in macOS's `sh` turns `\n` into a line break.
        printf '%s\n' "[{\"headRefName\":\"train/x\",\"body\":\"$body\",\"mergeCommit\":{\"oid\":\"$(cat "$LOG.merge")\"}}]"
        exit ;;
    *issues/*/comments*)
        review="{\"user\":{\"login\":\"$REVIEWER\"},\"body\":\"$REVIEW\"}"
        if [ -e "$LOG.comment" ]; then echo "[[$review],[{\"body\":\"$(cat "$LOG.comment")\"}]]"; else echo "[[$review]]"; fi
        exit ;;
    *issues/1/events*) if [ -n "$LABELLED" ]; then
            echo '[[{"id":1,"event":"labeled","actor":{"login":"a"},"label":{"name":"gate-change"},"created_at":"2"}]]'; exit; fi
        echo '[[{"id":1,"event":"closed","actor":{"login":"github-actions[bot]"}}]]'; exit ;;
    *repos/a/b/activity*) echo "[{\"after\":\"$HEAD\",\"timestamp\":\"1\"}]"; exit ;;
    *pulls/1/commits*)
        if [ -n "$FORCED" ]; then echo "[[{\"sha\":\"$LATE\"}]]"; exit; fi
        late=; if [ -n "$LATE" ]; then late=",{\"sha\":\"$LATE\"}"; fi
        echo "[[{\"sha\":\"$HEAD\"}$late]]"; exit ;;
    "api "*/statuses/*)
        if [ -n "$MUTE" ] && [ "${2##*/}" = "$HEAD" ]; then echo "GitHub is down" >&2; exit 1; fi
        echo "$*" >> "$LOG.statuses"; exit ;;
    *"/statuses?"*)
        sha=$(echo "$*" | sed 's/.*commits\/\([^/]*\)\/statuses.*/\1/')
        # Newest first, like GitHub.
        train=$(sed -n "s/.*statuses\/$sha .*description=\([#0-9 ]*merged as .*\)/{\"context\":\"train\",\"state\":\"success\",\"description\":\"\1\"},/p" "$LOG.statuses" 2>/dev/null | sed '1!G;h;$!d')
        if [ -n "$TOLD" ]; then train="{\"context\":\"train\",\"state\":\"failure\",\"description\":\"$TOLD\"},"; fi
        echo "[[$train{\"id\":1,\"context\":\"review\",\"state\":\"success\",\"creator\":{\"login\":\"coordinator\"}}]]"; exit ;;
esac
main() { git -C "$ORIGIN" rev-parse main; }
move() { git -C "$ORIGIN" update-ref refs/heads/main other; }
case "$1 $2" in
    "repo view") echo '{"nameWithOwner":"a/b","owner":{"login":"a"}}' ;;
    "pr list") if [ "$(state)" = closed ]; then echo '[]'; exit; fi
        needer=; if [ -n "$NEEDER" ]; then needer=",{\"number\":2,\"title\":\"${NEEDER_TITLE:-chore: y}\",\"body\":\"Depends on #1\n$NEEDER_BODY\",\"headRefOid\":\"$NEEDER\",\"isDraft\":false}"; fi
        label=; if [ -n "$LABELLED" ]; then label='{"name":"gate-change"}'; fi
        printf '%s\n' "[{\"number\":${NUMBER:-1},\"title\":\"$TITLE\",\"body\":\"$BODY\",\"headRefOid\":\"$HEAD\",\"isDraft\":$DRAFT,\"labels\":[$label],\"closingIssuesReferences\":[$LINKED]}$needer]" ;;
    "pr create")
        take=
        for arg in "$@"; do
            if [ -n "$take" ]; then printf '%s\n' "$arg" > "$LOG.body"; take=; fi
            if [ "$arg" = --body ]; then take=1; fi
        done
        if [ "$MOVES" = before ]; then move; fi
        echo https://github.com/a/b/pull/9 ;;
    "pr merge")
        if [ "$MOVES" = behind ]; then move; echo "the branch is behind" >&2; exit 1; fi
        if [ "$MOVES" = during ]; then move; fi
        case "$*" in *--squash*) ;; *) echo "Merge commits are not allowed" >&2; exit 1 ;; esac
        for check in gate review; do
            if ! grep -q "statuses/$COMMIT .*state=success .*context=$check " "$LOG.statuses"; then
                echo "Required status check \"$check\" is expected" >&2; exit 1
            fi
        done
        subject=; body=; take=
        for arg in "$@"; do
            case "$take" in subject) subject=$arg ;; body) body=$arg ;; esac
            take=; case "$arg" in --subject) take=subject ;; --body) take=body ;; esac
        done
        tree=$(git -C "$ORIGIN" merge-tree --write-tree main "$COMMIT")
        merge=$(git -C "$ORIGIN" -c user.name=a -c user.email=a@localhost commit-tree -p "$(main)" -m "$subject" -m "$body" "$tree")
        git -C "$ORIGIN" update-ref refs/heads/main "$merge"
        echo "$merge" > "$LOG.merge" ;;
    "pr view")
        if [ -e "$LOG.merge" ]; then echo "{\"state\":\"MERGED\",\"mergeCommit\":{\"oid\":\"$(cat "$LOG.merge")\"}}"
        else echo '{"state":"OPEN","mergeCommit":null}'; fi ;;
    "pr close")
        if [ "$3" = 1 ] && [ -n "$STUCK" ]; then echo "GitHub is down" >&2; exit 1; fi
        if [ "$3" = 1 ]; then echo closed > "$LOG.state"; fi ;;
    "pr comment")
        if [ -n "$GAGGED" ]; then echo "GitHub is down" >&2; exit 1; fi
        printf '%s' "$7" > "$LOG.comment" ;;
    "pr reopen")
        if [ -n "$JAMMED" ]; then echo "GitHub is down" >&2; exit 1; fi
        echo open > "$LOG.state" ;;
    "api "*/pulls/1)
        if grep -q "^pr close 1 " "$LOG"; then NOW=${LATE:-$NOW}; fi
        echo "{\"state\":\"$(state)\",\"merged\":false,\"head\":{\"sha\":\"${NOW:-$HEAD}\"}}" ;;
    "api "*check-runs/1/annotations) echo "${NOTES:-[]}" ;;
    "api "*check_suite_id=5)
        echo "{\"workflow_runs\":[{\"path\":\"${WORKFLOW:-.github/workflows/ci.yml}\",\"event\":\"${EVENT:-pull_request}\",\"head_sha\":\"${RUN_HEAD:-$(cat "$LOG.checked")}\"}]}" ;;
    "api "*check-runs*)
        echo "$2" | sed 's/.*commits\/\([^/]*\)\/.*/\1/' > "$LOG.checked"
        echo "{\"check_runs\":[{\"id\":1,\"conclusion\":\"${GATE:-success}\",\"check_suite\":{\"id\":5}}]}" ;;
    *) echo '{}' ;;
esac
"#;

/// Like the ruleset: `main` changes only through a PR. The program above only squashes.
const HOOK: &str = r#"#!/bin/sh
if [ "$1" = refs/heads/main ]; then echo "$1" >> "$LOG.pushed"; exit 1; fi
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
        Self::with_file(name, "pr")
    }

    /// The PR adds this file.
    fn with_file(name: &str, file: &str) -> Self {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("land-{name}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        git(
            &root,
            &["init", "--quiet", "--bare", "-b", "main", "origin"],
        );
        git(&root, &["init", "--quiet", "-b", "main", "work"]);
        program(&root.join("bin/gh"), GH);
        let work = root.join("work");
        let run = |args: &[&str]| git(&work, args);
        let commit = |name: &str| {
            fs::create_dir_all(work.join(name).parent().unwrap()).unwrap();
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
        let head = commit(file);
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
        program(&root.join("origin/hooks/update"), HOOK);
        Self {
            root,
            base,
            other,
            head,
            commit: tested,
        }
    }

    fn land(&self, vars: &[(&str, &str)]) -> Output {
        self.land_as(1, vars)
    }

    /// Lands the PR's commit as PR `number`.
    fn land_as(&self, number: u64, vars: &[(&str, &str)]) -> Output {
        let title = vars.iter().find(|(name, _)| *name == "TITLE");
        let title = title.map_or("chore: x", |(_, title)| title);
        let batch = format!(
            r#"{{"base":"{}","commit":"{}","prs":[{{"number":{number},"head":"{}","title":"{title}"}}],"refused":[]}}"#,
            self.base, self.commit, self.head
        );
        let vars = [&[("BATCH", &batch[..])], vars].concat();
        let number = number.to_string();
        let vars = [&vars[..], &[("NUMBER", &number[..])]].concat();
        self.train(&["--land", "../bundle"], &vars)
    }

    /// Runs the job `pick`. Returns the batch.
    fn pick(&self) -> String {
        self.pick_with(&[])
    }

    fn pick_with(&self, vars: &[(&str, &str)]) -> String {
        let file = self.root.join("output");
        fs::write(&file, "").unwrap();
        let output = [("GITHUB_OUTPUT", file.to_str().unwrap())];
        let out = self.train(&["--pick", "../picked"], &[&output[..], vars].concat());
        assert!(out.status.success(), "{out:?}");
        let text = fs::read_to_string(&file).unwrap();
        let batch = text.lines().find_map(|l| l.strip_prefix("batch="));
        batch.unwrap().to_owned()
    }

    /// The merge commit that GitHub makes for a PR, and that CI tests: `main` with this commit.
    fn github_merge(&self, head: &str) -> String {
        let work = self.root.join("work");
        git(&work, &["fetch", "--quiet", "origin", "main"]);
        let tree = git(&work, &["merge-tree", "--write-tree", "FETCH_HEAD", head]);
        let parents = ["-p", "FETCH_HEAD", "-p", head];
        let args = [&["commit-tree", "-m", "by GitHub"], &parents[..], &[&tree]].concat();
        let merge = git(&work, &args);
        let to = format!("{merge}:refs/pull/1/merge");
        git(&work, &["push", "--quiet", "--force", "origin", &to]);
        merge
    }

    /// Puts a file on `main`, as a merge would.
    fn add_to_main(&self, path: &str, text: &str) {
        let work = self.root.join("work");
        git(&work, &["fetch", "--quiet", "origin", "main"]);
        git(&work, &["checkout", "--quiet", "--detach", "FETCH_HEAD"]);
        let file = work.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
        git(&work, &["add", "--all"]);
        let args = ["-c", "commit.gpgsign=false", "commit", "-qm", "a"];
        git(&work, &args);
        git(
            &work,
            &["push", "--quiet", "origin", "HEAD:refs/heads/next"],
        );
        let moved = ["update-ref", "refs/heads/main", "refs/heads/next"];
        git(&self.root.join("origin"), &moved);
    }

    /// Whether the last `pick` set this output.
    fn has_output(&self, name: &str) -> bool {
        let text = fs::read_to_string(self.root.join("output")).unwrap();
        text.lines().any(|l| l == format!("{name}=yes"))
    }

    /// Whether `pick` finds that CI tested this batch already.
    fn is_tested(&self, vars: &[(&str, &str)]) -> bool {
        let batch = self.pick_with(vars);
        assert!(batch.contains(r#""number":1"#), "not ready: {batch}");
        let tested = self.has_output("tested");
        assert_eq!(tested, !batch.contains(r#""tested":null"#), "{batch}");
        tested
    }

    fn train(&self, args: &[&str], vars: &[(&str, &str)]) -> Output {
        self.train_with(env!("CARGO_BIN_EXE_xtask").as_ref(), args, vars)
    }

    fn train_with(&self, program: &Path, args: &[&str], vars: &[(&str, &str)]) -> Output {
        let path = std::env::var("PATH").unwrap();
        Command::new(program)
            .arg("train")
            .args(args)
            .current_dir(self.root.join("work"))
            .env(
                "PATH",
                format!("{}:{path}", self.root.join("bin").display()),
            )
            // The train runs these tests too, and works in the folder that it gives them.
            .env("CARGO_TARGET_DIR", self.root.join("target"))
            .env("TEST_RESULT", "success")
            .env("ORIGIN", self.root.join("origin"))
            .env("LOG", self.root.join("log"))
            .env("HEAD", &self.head)
            .env("COMMIT", &self.commit)
            .envs([
                ("DRAFT", "false"),
                ("MOVES", "never"),
                ("TITLE", "chore: x"),
                ("BODY", ""),
                ("LINKED", ""),
                ("REVIEW", "Review round 1. No findings."),
                ("REVIEWER", "a"),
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
fn main_gets_what_was_tested_through_a_pr() {
    let fixture = Fixture::new("merge");
    let out = fixture.land(&[]);
    assert!(out.status.success(), "{out:?}");
    let origin = fixture.root.join("origin");
    let tree = |c: &str| git(&origin, &["rev-parse", &format!("{c}^{{tree}}")]);
    assert_eq!(tree("main"), tree(&fixture.commit));
    let log = fixture.log();
    assert!(
        log.contains("pr merge") && !log.contains("workflow run"),
        "{log}"
    );
    // One commit on top of the old `main`, and the PR knows it.
    let commit = fixture.main();
    let parents = git(&origin, &["rev-list", "--parents", "-n1", "main"]);
    assert_eq!(parents, format!("{commit} {}", fixture.base));
    assert!(
        log.contains(&format!("description=#1 merged as {commit}")),
        "{log}"
    );
    assert!(log.contains("pr close 1 "), "{log}");
    assert_eq!(git(&origin, &["branch", "--list", "train/*"]), "");
    // It didn't even try to push.
    assert!(!fixture.root.join("log.pushed").exists());
}

/// The note that the job `gate` leaves.
fn note(merge: &str, ecs: f64) -> String {
    let numbers = format!(r#"{{\"coverage\":{{\"kepler-ecs\":{ecs}}}}}"#);
    format!(r#"{{"title":"tested","message":"{merge} {numbers}"}}"#)
}

#[test]
fn what_ci_tested_lands_without_a_test() {
    let fixture = Fixture::new("tested");
    let notes = format!("[{}]", note(&fixture.github_merge(&fixture.head), 90.5));
    let batch = fixture.pick_with(&[("NOTES", &notes)]);
    assert!(fixture.has_output("tested") && fixture.has_output("work"));

    let bundle = fixture.root.join("bundle");
    fs::rename(fixture.root.join("picked"), bundle).unwrap();
    let work = fixture.root.join("work");
    let commit = git(&work, &["rev-parse", "refs/train/batch"]);
    let vars = [
        ("BATCH", &batch[..]),
        ("COMMIT", &commit),
        ("TEST_RESULT", "skipped"),
    ];
    let out = fixture.land(&vars);
    assert!(out.status.success(), "{out:?}");
    let origin = fixture.root.join("origin");
    let tree = |c: &str| git(&origin, &["rev-parse", &format!("{c}^{{tree}}")]);
    assert_eq!(tree("main"), tree(&fixture.head));
    let log = fixture.log();
    assert!(log.contains("pr close 1 "), "{log}");
    // With the numbers of CI.
    assert!(
        log.contains("chore(baselines): stricter after #1")
            && log.contains("kepler-ecs: new, 90.5%"),
        "{log}"
    );
}

#[test]
fn a_skipped_test_alone_lands_nothing() {
    let fixture = Fixture::new("skipped");
    let batch = fixture.pick();
    assert!(!fixture.has_output("tested"));
    let out = fixture.land(&[("BATCH", &batch), ("TEST_RESULT", "skipped")]);
    assert!(!out.status.success(), "{out:?}");
    assert_eq!(fixture.main(), fixture.base);
}

#[test]
fn a_moved_main_is_tested_again() {
    let fixture = Fixture::new("moved");
    let notes = format!("[{}]", note(&fixture.github_merge(&fixture.head), 90.5));
    assert!(fixture.is_tested(&[("NOTES", &notes)]));
    fixture.add_to_main("later", "");
    assert!(!fixture.is_tested(&[("NOTES", &notes)]));
}

#[test]
fn new_baselines_count_if_the_numbers_hold_them() {
    let fixture = Fixture::new("baselines");
    let merge = fixture.github_merge(&fixture.head);
    let baseline = "{\"kepler-ecs\": 90}";
    fixture.add_to_main("gates/baselines/coverage.json", baseline);
    let is_tested = |notes: &str| fixture.is_tested(&[("NOTES", notes)]);
    assert!(is_tested(&format!("[{}]", note(&merge, 90.5))));
    assert!(!is_tested(&format!("[{}]", note(&merge, 80.0))));
    // Without numbers, nobody knows.
    for numbers in ["", "{}", r#"{\"coverage\":{}}"#] {
        let notes = format!(r#"[{{"title":"tested","message":"{merge} {numbers}"}}]"#);
        assert!(!is_tested(&notes), "{numbers}");
    }
}

#[test]
fn a_forged_check_is_tested_again() {
    let fixture = Fixture::new("forged");
    let merge = fixture.github_merge(&fixture.head);
    let real = note(&merge, 90.5);
    let notes = format!("[{real}]");
    assert!(fixture.is_tested(&[("NOTES", &notes)]));
    for forged in [
        ("WORKFLOW", ".github/workflows/mine.yml"),
        // By hand, on a branch.
        ("EVENT", "workflow_dispatch"),
        ("RUN_HEAD", &fixture.other),
    ] {
        assert!(
            !fixture.is_tested(&[("NOTES", &notes), forged]),
            "{forged:?}"
        );
    }
    let untested = note(&fixture.base, 90.5);
    let option = note("--upload-pack=touch x", 90.5);
    let other_title = real.replace("tested", "note");
    for notes in [
        format!("[{real},{real}]"),
        format!("[{untested}]"),
        format!("[{option}]"),
        format!("[{other_title}]"),
        "[]".into(),
        "nonsense".into(),
    ] {
        assert!(!fixture.is_tested(&[("NOTES", &notes)]), "{notes}");
    }
}

#[test]
fn a_red_gate_lands_nothing_whatever_its_note_says() {
    let fixture = Fixture::new("red");
    let notes = format!("[{}]", note(&fixture.github_merge(&fixture.head), 90.5));
    let red = [("NOTES", &notes[..]), ("GATE", "failure")];
    let batch = fixture.pick_with(&red);
    assert!(batch.contains(r#""prs":[]"#), "{batch}");
    assert!(!fixture.has_output("tested"));
    // `land` tells the PR why, once.
    assert!(fixture.has_output("work"));
    fixture.pick_with(&[&red[..], &[("TOLD", "the check `gate` failed")]].concat());
    assert!(!fixture.has_output("work"));
}

#[test]
fn a_pr_that_touches_the_rules_is_tested_again() {
    for (name, file) in [("rules", "clippy.toml"), ("plain", "a.toml")] {
        let fixture = Fixture::with_file(&format!("touches-{name}"), file);
        let notes = format!("[{}]", note(&fixture.github_merge(&fixture.head), 90.5));
        let tested = fixture.is_tested(&[("NOTES", &notes), ("LABELLED", "yes")]);
        assert_eq!(tested, name == "plain");
    }
}

#[test]
fn a_stack_was_tested_with_its_last_pr() {
    let fixture = Fixture::new("stack");
    let work = fixture.root.join("work");
    git(&work, &["checkout", "--quiet", "--detach", &fixture.head]);
    fs::write(work.join("upper"), "").unwrap();
    git(&work, &["add", "--all"]);
    let args = ["-c", "commit.gpgsign=false", "commit", "-qm", "a"];
    git(&work, &args);
    let upper = git(&work, &["rev-parse", "HEAD"]);
    git(
        &work,
        &["push", "--quiet", "origin", "HEAD:refs/heads/upper"],
    );
    let both = format!("[{}]", note(&fixture.github_merge(&upper), 90.5));
    assert!(fixture.is_tested(&[("NOTES", &both), ("NEEDER", &upper)]));
    let lower = format!("[{}]", note(&fixture.github_merge(&fixture.head), 90.5));
    assert!(!fixture.is_tested(&[("NOTES", &lower), ("NEEDER", &upper)]));
}

#[test]
fn new_dependencies_start_ci_on_main_for_its_cache() {
    let train = Fixture::with_file("dependencies", "Cargo.lock");
    let out = train.land(&[]);
    assert!(out.status.success(), "{out:?}");
    let log = train.log();
    let (merge, ci) = (log.find("pr merge"), log.find("workflow run ci.yml"));
    assert!(merge.is_some() && merge < ci, "{log}");
}

#[test]
fn a_main_that_moves_before_the_merge_is_left_alone() {
    let fixture = Fixture::new("before");
    let out = fixture.land(&[("MOVES", "before")]);
    fixture.assert_retries(&out, &fixture.other);
    let log = fixture.log();
    assert!(
        log.contains("pr close") && !log.contains("pr merge"),
        "{log}"
    );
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
fn a_new_title_starts_a_new_train() {
    let fixture = Fixture::new("retitled");
    // `pick` saw a title that needs no change file.
    let batch = fixture.pick();
    let bundle = fixture.root.join("bundle");
    fs::rename(fixture.root.join("picked"), bundle).unwrap();
    let out = fixture.land(&[("BATCH", &batch), ("TITLE", "fix: x")]);
    fixture.assert_retries(&out, &fixture.base);
}

#[test]
fn a_stacked_pr_answers_only_for_its_own_change() {
    let fixture = Fixture::new("own");
    let work = fixture.root.join("work");
    let commit = |file: &str| {
        let path = work.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
        git(&work, &["add", "--all"]);
        let args = ["-c", "commit.gpgsign=false", "commit", "-qm", "a"];
        git(&work, &args);
        git(&work, &["rev-parse", "HEAD"])
    };
    let pick = |parent: &str, child: &str| {
        git(&work, &["push", "--quiet", "origin", "HEAD:refs/heads/own"]);
        fixture.pick_with(&[
            ("TITLE", "refactor(ecs): x"),
            ("HEAD", parent),
            ("NEEDER_TITLE", "fix(cli): y"),
            ("NEEDER", child),
        ])
    };
    let engine = commit("crates/a.rs");
    let app = commit("apps/a.rs");
    let batch = pick(&engine, &app);
    assert!(batch.contains(r#""refused":[]"#), "{batch}");
    assert!(batch.contains(r#""number":2"#), "{batch}");
    let both = commit("crates/b.rs");
    let batch = pick(&engine, &both);
    assert!(batch.contains("add a change file"), "{batch}");
    let (_, prs) = batch.split_once(r#""prs":["#).unwrap();
    let (prs, _) = prs.split_once(']').unwrap();
    assert!(!prs.contains(r#""number":2"#), "{batch}");
}

#[test]
fn an_old_change_file_under_a_new_name_is_not_new() {
    let fixture = Fixture::new("notes");
    let work = fixture.root.join("work");
    let note = |what: &str| format!("---\ndefault: patch\n---\n\n# {what}\n");
    let write = |path: &str, text: &str| {
        let path = work.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    };
    let commit = || {
        git(&work, &["add", "--all"]);
        let args = ["-c", "commit.gpgsign=false", "commit", "-qm", "a"];
        git(&work, &args);
        git(&work, &["rev-parse", "HEAD"])
    };
    write(".changeset/old.md", &note("Rows keep their order"));
    let main = commit();
    git(&work, &["push", "--quiet", "origin", "HEAD:next"]);
    let origin = fixture.root.join("origin");
    git(&origin, &["update-ref", "refs/heads/main", &main]);

    let is_refused = |name: &str, change: &dyn Fn()| {
        git(&work, &["checkout", "--quiet", "--detach", &main]);
        write("crates/a.rs", name);
        change();
        let head = commit();
        let branch = format!("HEAD:refs/heads/{name}");
        git(&work, &["push", "--quiet", "origin", &branch]);
        let batch = fixture.pick_with(&[("TITLE", "fix: a"), ("HEAD", &head)]);
        batch.contains("add a change file")
    };
    let old = work.join(".changeset/old.md");
    let new = work.join(".changeset/new.md");
    assert!(is_refused("renamed", &|| fs::rename(&old, &new).unwrap()));
    assert!(is_refused("copied", &|| {
        fs::copy(&old, &new).unwrap();
    }));
    // Such as a revert, which deletes the old file.
    assert!(!is_refused("replaced", &|| {
        fs::remove_file(&old).unwrap();
        fs::write(&new, note("Rows keep their size")).unwrap();
    }));
}

#[test]
fn a_merge_that_github_refuses_is_tried_again() {
    let fixture = Fixture::new("behind");
    let out = fixture.land(&[("MOVES", "behind")]);
    fixture.assert_retries(&out, &fixture.other);
}

#[test]
fn an_untested_merge_fails_and_gets_the_gates() {
    let fixture = Fixture::new("during");
    let out = fixture.land(&[("MOVES", "during")]);
    assert!(!out.status.success(), "{out:?}");
    let log = fixture.log();
    assert!(log.contains("workflow run ci.yml"), "{log}");
    // It is on `main` all the same, so the next train must not take it again.
    let merged = format!("description=#1 merged as {}", fixture.main());
    assert!(log.contains(&merged), "{log}");
}

#[test]
fn a_pr_with_newer_commits_stays_open() {
    let fixture = Fixture::new("newer");
    let out = fixture.land(&[("NOW", "newer")]);
    assert!(out.status.success(), "{out:?}");
    assert!(!fixture.log().contains("pr close"), "{out:?}");
}

#[test]
fn a_push_right_before_the_close_opens_the_pr_again() {
    let fixture = Fixture::new("late");
    let out = fixture.land(&[("LATE", "newer")]);
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    let close = log.find("pr close 1 ").expect(&log);
    assert!(log[close..].contains("pr reopen 1 "), "{log}");
    // Still true: that commit is on `main`.
    assert!(log[..close].contains("pr comment 1 "), "{log}");
}

#[test]
fn the_next_train_opens_what_stayed_closed() {
    let fixture = Fixture::new("jammed");
    let out = fixture.land(&[("LATE", "newer"), ("JAMMED", "yes")]);
    assert!(!out.status.success(), "{out:?}");
    let first = fixture.log().len();

    let batch = fixture.pick_with(&[("LATE", "newer")]);
    let log = fixture.log();
    assert!(
        !log[first..].contains("pr reopen"),
        "`pick` only reads: {log}"
    );
    let picked = log.len();

    let vars = [("BATCH", &batch[..]), ("TEST_RESULT", "skipped")];
    let out = fixture.land(&[&vars[..], &[("LATE", "newer")]].concat());
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    assert_eq!(log[picked..].matches("pr reopen 1 ").count(), 1, "{log}");
    assert_eq!(log.matches("pr comment").count(), 1, "{log}");
}

#[test]
fn the_next_train_closes_what_stayed_open() {
    let fixture = Fixture::new("stuck");
    let out = fixture.land(&[("STUCK", "yes")]);
    assert!(!out.status.success(), "{out:?}");
    let main = fixture.main();
    let first = fixture.log().len();

    let batch = fixture.pick();
    let picked = fixture.log().len();
    let log = fixture.log();
    for write in ["pr close", "-f state=", "pr comment"] {
        assert!(!log[first..].contains(write), "`pick` only reads: {log}");
    }

    // Still stuck: the train says so.
    let vars = [("BATCH", &batch[..]), ("TEST_RESULT", "skipped")];
    let out = fixture.land(&[&vars[..], &[("STUCK", "yes")]].concat());
    assert!(!out.status.success(), "{out:?}");

    let out = fixture.land(&vars);
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    assert!(log[picked..].contains("pr close 1 "), "{log}");
    let comment = format!("Merged by the train as {main}.");
    assert_eq!(log.matches(&comment).count(), 1, "{log}");
    // It landed once.
    assert_eq!(fixture.main(), main);
    assert_eq!(log.matches("pr merge").count(), 1, "{log}");
}

#[test]
fn the_next_train_comments_what_got_no_comment() {
    let fixture = Fixture::new("gagged");
    let out = fixture.land(&[("GAGGED", "yes")]);
    assert!(!out.status.success(), "{out:?}");
    let main = fixture.main();
    // Open, so the next train finds it.
    assert!(!fixture.log().contains("pr close 1 "), "{out:?}");

    let batch = fixture.pick();
    let vars = [("BATCH", &batch[..]), ("TEST_RESULT", "skipped")];
    let out = fixture.land(&vars);
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    let comment = format!("Merged by the train as {main}.");
    assert_eq!(log.matches(&comment).count(), 2, "one failed: {log}");
    assert_eq!(
        fs::read_to_string(fixture.root.join("log.comment")).unwrap(),
        comment
    );
    assert!(log.contains("pr close 1 "), "{log}");
    assert_eq!(log.matches("pr merge").count(), 1, "{log}");
}

#[test]
fn text_from_a_pr_closes_no_issue() {
    let fixture = Fixture::new("title");
    let out = fixture.land(&[("TITLE", "fix: closes #123")]);
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    assert!(!log.contains("#123"), "{log}");
    // Else GitHub takes the messages of the PR's commits.
    let merge = log.lines().find(|l| l.starts_with("pr merge")).unwrap();
    assert!(
        merge.contains("--subject chore(train): merge #1 --body "),
        "{merge}"
    );
}

#[test]
fn the_train_closes_the_issues_that_github_links() {
    let fixture = Fixture::new("linked");
    let issue = |number: u64, place: &str| {
        let (owner, name) = place.split_once('/').unwrap();
        format!(
            r#"{{"number":{number},"repository":{{"name":"{name}","owner":{{"login":"{owner}"}}}}}}"#
        )
    };
    let linked = [issue(7, "a/b"), issue(8, "c/d")].join(",");
    // GitHub sees no keyword in code, so its list doesn't have #12.
    let body = "For example:\\n\\n    Closes #12\\n\\nCloses #7";
    let out = fixture.land(&[("BODY", body), ("LINKED", &linked)]);
    assert!(out.status.success(), "{out:?}");
    let train = fs::read_to_string(fixture.root.join("log.body")).unwrap();
    assert!(train.ends_with("\nCloses #7\n"), "{train}");
    assert!(!train.contains("#12") && !train.contains("#8"), "{train}");
}

#[test]
fn the_next_train_marks_what_landed_unmarked() {
    let fixture = Fixture::new("mute");
    let out = fixture.land(&[("MUTE", "yes")]);
    assert!(!out.status.success(), "{out:?}");
    let main = fixture.main();
    assert_ne!(main, fixture.base);
    assert!(!fixture.log().contains("pr close 1 "), "{out:?}");

    // The train's PR says what it carried, so the PR isn't taken twice.
    let batch = fixture.pick();
    assert!(batch.contains(r#""prs":[]"#), "{batch}");
    let landed = format!(
        r#""landed":[{{"commit":"{main}","head":"{}","#,
        fixture.head
    );
    assert!(batch.contains(&landed), "{batch}");

    let vars = [("BATCH", &batch[..]), ("TEST_RESULT", "skipped")];
    let out = fixture.land(&vars);
    assert!(out.status.success(), "{out:?}");
    let log = fixture.log();
    assert!(log.contains("pr close 1 "), "{log}");
    assert_eq!(fixture.main(), main);
    assert_eq!(log.matches("pr merge").count(), 1, "{log}");
}

#[test]
fn what_needs_an_unmarked_landing_can_go() {
    let fixture = Fixture::new("needer");
    let out = fixture.land(&[("MUTE", "yes")]);
    assert!(!out.status.success(), "{out:?}");

    // #1 is on `main`, though no status says so yet.
    let batch = fixture.pick_with(&[("NEEDER", &fixture.other)]);
    let needer = format!(
        r#""prs":[{{"brings_gates":false,"head":"{}","number":2,"title":"chore: y"}}]"#,
        fixture.other
    );
    assert!(batch.contains(&needer), "{batch}");
}

#[test]
fn the_next_train_opens_what_a_force_push_left_closed() {
    let fixture = Fixture::new("forced");
    let out = fixture.land(&[("LATE", "newer"), ("JAMMED", "yes")]);
    assert!(!out.status.success(), "{out:?}");

    // The landed commit isn't in the PR anymore. The train's commit on `main` still names it.
    let forced = [("LATE", "newer"), ("FORCED", "yes")];
    let batch = fixture.pick_with(&forced);
    assert!(batch.contains(r#""reopen":[1]"#), "{batch}");
    let picked = fixture.log().len();

    let vars = [("BATCH", &batch[..]), ("TEST_RESULT", "skipped")];
    let out = fixture.land(&[&vars[..], &forced[..]].concat());
    assert!(out.status.success(), "{out:?}");
    assert_eq!(fixture.log()[picked..].matches("pr reopen 1 ").count(), 1);
}

#[test]
fn an_edited_train_description_lands_nothing() {
    let fixture = Fixture::new("edited");
    // A merged train's PR, edited after the merge to name the open PR. Its commit doesn't.
    fs::write(fixture.root.join("log.merge"), &fixture.base).unwrap();
    let claim = format!("- #1 at {}", fixture.head);
    fs::write(fixture.root.join("log.body"), &claim).unwrap();
    let batch = fixture.pick();
    assert!(batch.contains(r#""landed":[]"#), "{batch}");
    assert!(
        batch.contains(r#""number":1,"title":"chore: x"}]"#),
        "{batch}"
    );
}

#[test]
fn a_pr_that_another_workflow_closed_stays_closed() {
    let fixture = Fixture::new("stale");
    fs::write(fixture.root.join("log.state"), "closed").unwrap();
    let batch = fixture.pick();
    assert!(batch.contains(r#""reopen":[]"#), "{batch}");
}

#[test]
fn another_pr_at_the_same_commit_lands_nothing() {
    let fixture = Fixture::new("twin");
    // #2 has the same commit as #1, and a train merged #2.
    let out = fixture.land_as(2, &[]);
    assert!(out.status.success(), "{out:?}");
    let batch = fixture.pick();
    assert!(batch.contains(r#""landed":[]"#), "{batch}");
    assert!(
        batch.contains(r#""number":1,"title":"chore: x"}]"#),
        "{batch}"
    );
}

#[test]
fn a_stacked_pr_that_another_workflow_closed_stays_closed() {
    let fixture = Fixture::new("stacked");
    // #1 is stacked on #2: it holds #2's landed commit, and one more.
    let out = fixture.land_as(2, &[]);
    assert!(out.status.success(), "{out:?}");
    fs::write(fixture.root.join("log.state"), "closed").unwrap();
    let batch = fixture.pick_with(&[("NOW", "newer"), ("LATE", "newer")]);
    assert!(batch.contains(r#""reopen":[]"#), "{batch}");
}

#[test]
fn the_gates_run_again_after_they_replaced_the_program() {
    let fixture = Fixture::new("rebuilt");
    let batch = fixture.pick();
    // Like the build in the gates: it takes the running program away. Then the gates fail.
    let program_file = fixture.root.join("xtask");
    copy_program(env!("CARGO_BIN_EXE_xtask").as_ref(), &program_file);
    let cargo =
        "#!/bin/sh\necho \"$CARGO_TARGET_DIR\" >> \"$LOG.gates\"\nrm -f \"$BUILT\"\nexit 1\n";
    program(&fixture.root.join("bin/cargo"), cargo);
    // The copy from the last train, which macOS doesn't let us overwrite once it ran.
    let (copy, old) = (
        fixture.root.join("target/train-xtask"),
        fixture.root.join("old"),
    );
    fs::hard_link(&copy, &old).unwrap();
    let vars = [
        ("BATCH", &batch[..]),
        ("BUILT", program_file.to_str().unwrap()),
        // The gates run in another folder, where this would be another place.
        ("CARGO_TARGET_DIR", "../target"),
    ];
    let out = fixture.train_with(&program_file, &["--test", "../picked"], &vars);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("`main` itself fails"), "{out:?}");
    // Once for the batch and once for `main`.
    let gates = fs::read_to_string(fixture.root.join("log.gates")).unwrap();
    assert_eq!(gates.lines().count(), 2);
    assert!(gates.lines().all(|l| l.starts_with('/')), "{gates}");
    let inode = |file: &Path| fs::metadata(file).unwrap().ino();
    assert_ne!(inode(&copy), inode(&old));
}

#[test]
fn a_train_that_cant_copy_itself_leaves_no_checkout() {
    let fixture = Fixture::new("uncopied");
    let batch = fixture.pick();
    // A folder in the place of the copy, so the copy fails.
    let copy = fixture.root.join("target/train-xtask");
    fs::remove_file(&copy).unwrap();
    fs::create_dir(&copy).unwrap();
    let out = fixture.train(&["--test", "../picked"], &[("BATCH", &batch)]);
    let error = String::from_utf8_lossy(&out.stderr);
    assert!(error.contains("can't copy this program"), "{out:?}");
    let checkouts = git(&fixture.root.join("work"), &["worktree", "list"]);
    assert_eq!(checkouts.lines().count(), 1, "{checkouts}");
}

#[test]
fn a_pr_without_a_review_on_record_is_refused() {
    let fixture = Fixture::new("record");
    let ready = |vars: &[(&str, &str)]| fixture.pick_with(vars).contains(r#""number":1"#);
    assert!(ready(&[]));
    assert!(ready(&[("REVIEWER", "coordinator")]));

    let stranger = [("REVIEWER", "stranger")];
    let batch = fixture.pick_with(&stranger);
    assert!(batch.contains(r#""prs":[]"#), "{batch}");
    assert!(batch.contains("`No review: <reason>`"), "{batch}");
    // `land` checks again, because the comment can be gone since.
    let out = fixture.land(&stranger);
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("#1 changed"),
        "{out:?}"
    );
    fixture.assert_retries(&out, &fixture.base);
}

#[test]
fn a_reason_for_no_review_counts_only_for_docs_tests_and_small_fixes() {
    let none = [("REVIEW", "Looks good"), ("BODY", "No review: a typo")];
    let code = Fixture::new("excuse-code");
    let batch = code.pick_with(&none);
    assert!(batch.contains("pr isn't docs or a test"), "{batch}");
    let fix = [&none[..], &[("TITLE", "fix: x")]].concat();
    assert!(code.pick_with(&fix).contains(r#""number":1"#));

    let docs = Fixture::with_file("excuse-docs", "README.md");
    assert!(docs.pick_with(&none).contains(r#""number":1"#));
    let batch = docs.pick_with(&none[..1]);
    assert!(batch.contains(r#""prs":[]"#), "{batch}");

    // Code of the PR below it, which has a review, doesn't count for the docs on top.
    let work = code.root.join("work");
    git(&work, &["checkout", "--quiet", "--detach", &code.head]);
    fs::write(work.join("page.md"), "a\n").unwrap();
    git(&work, &["add", "page.md"]);
    let args = ["-c", "commit.gpgsign=false", "commit", "-qm", "docs: a"];
    git(&work, &args);
    let upper = git(&work, &["rev-parse", "HEAD"]);
    git(
        &work,
        &["push", "--quiet", "origin", "HEAD:refs/heads/upper"],
    );
    let stack = [
        &fix[..],
        &[("NEEDER", &upper[..]), ("NEEDER_TITLE", "docs: a")],
    ]
    .concat();
    let stack = [&stack[..], &[("NEEDER_BODY", "No review: a page")]].concat();
    let batch = code.pick_with(&stack);
    assert!(batch.contains(r#""number":2"#), "{batch}");
}

/// Runs `land` with what an earlier `pick` said about the PR.
fn land_picked(fixture: &Fixture, picked: &[(&str, &str)], now: &[(&str, &str)]) -> String {
    let batch = fixture.pick_with(picked);
    assert!(!batch.contains(r#""refused":[]"#), "{batch}");
    let out = fixture.train(
        &["--land", "../picked"],
        &[&[("BATCH", &batch[..])], now].concat(),
    );
    assert!(out.status.success(), "{out:?}");
    fixture.log()
}

#[test]
fn a_refusal_is_checked_again_before_it_is_posted() {
    let label = [("LABELLED", "yes")];
    let fixture = Fixture::with_file("late-label", "clippy.toml");
    let log = land_picked(&fixture, &[], &label);
    assert!(!log.contains("state=failure"), "{log}");
    // A label starts no train, so this one does.
    assert!(log.contains("workflow run train.yml"), "{log}");

    let fixture = Fixture::with_file("no-label", "clippy.toml");
    let log = land_picked(&fixture, &[], &[]);
    assert!(log.contains("state=failure"), "{log}");
    assert!(log.contains("needs the owner's label"), "{log}");
    assert!(!log.contains("workflow run"), "{log}");

    for (name, before) in [
        ("late-gate", ("GATE", "failure")),
        ("late-review", ("REVIEW", "Hello")),
    ] {
        let fixture = Fixture::new(name);
        let log = land_picked(&fixture, &[before], &[]);
        assert!(!log.contains("state=failure"), "{name}: {log}");
        let fixture = Fixture::new(&format!("{name}-again"));
        let log = land_picked(&fixture, &[before], &[before]);
        assert!(log.contains("state=failure"), "{name}: {log}");
    }
}

/// A new rule and its exceptions can only pass together, with the gates of the batch.
#[test]
fn a_labelled_change_of_the_gates_is_tested_with_its_own() {
    for (name, file, own) in [
        ("own-gates", "xtask/new.rs", true),
        ("same-gates", "clippy.toml", false),
    ] {
        let fixture = Fixture::with_file(name, file);
        let batch = fixture.pick_with(&[("LABELLED", "yes")]);
        assert!(
            batch.contains(&format!(r#""brings_gates":{own}"#)),
            "{batch}"
        );
        // Says what somebody asks of it. The gates of this program start with the format.
        let cargo = "#!/bin/sh\necho \"$* token:$GH_TOKEN\" >> \"$LOG.cargo\"\n[ \"$1\" = run ]\n";
        program(&fixture.root.join("bin/cargo"), cargo);
        let vars = [("BATCH", &batch[..]), ("GH_TOKEN", "secret")];
        let out = fixture.train(&["--test", "../picked"], &vars);
        assert_eq!(out.status.success(), own, "{out:?}");
        let asked = fs::read_to_string(fixture.root.join("log.cargo")).unwrap();
        let first = asked.lines().next().unwrap();
        let gates = "run --quiet --locked --package xtask -- gate --no-mutants token:";
        assert_eq!(first == gates, own, "{asked}");
    }
}
