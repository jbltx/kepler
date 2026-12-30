//! The check `loosening` of a PR, apart from the gate. The workflow loosening.yml runs it when CI
//! starts or ends for a PR, when the PR gets a new base, and on each status `gate-review`, so that
//! setting the status turns the check green without a new run of the gate.
//!
//! The status belongs to one commit. A merge of `main` makes a new one, so the check also takes a
//! `gate-review` of an earlier commit of the PR if that one loosened the same lines.
//!
//! It runs code from `main` only, and reads the PR's commits with git: its token can write.

use std::path::Path;

use serde_json::Value;

use crate::{
    Result,
    loosening::{self, Files},
    run::{output, output_in},
};

/// The status that this check sets.
pub const CONTEXT: &str = "loosening";
/// The status that a reviewer who didn't write the PR sets to accept a looser gate.
const REVIEW: &str = "gate-review";
/// Only these count, and never for a fork. `agents-crew-review[bot]` is the review app of
/// decision 0011: another model than the author's judges the loosening, then sets this status.
const REVIEWERS: [&str; 3] = ["jbltx", "github-actions[bot]", "agents-crew-review[bot]"];
/// Where the PR's commits and its base go, apart from the branches of the checkout.
const PR_REF: &str = "refs/kepler/pr";
const BASE_REF: &str = "refs/kepler/base";

/// What a commit loosens, against where it left the base.
#[derive(Debug, PartialEq, Eq)]
struct Loosening {
    found: Vec<String>,
    /// The lines that the gate files of `found` lost and gained, without where they are: after a
    /// merge of `main`, the same change sits at other line numbers.
    lines: Vec<String>,
}

/// What the check says.
#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    Tight,
    Reviewed { by: String },
    Carried { from: String, by: String },
    Looser { found: Vec<String> },
}

impl Verdict {
    fn state(&self) -> &'static str {
        match self {
            Self::Looser { .. } => "failure",
            _ => "success",
        }
    }

    fn description(&self) -> String {
        let text = match self {
            Self::Tight => "no gate gets looser".to_owned(),
            Self::Reviewed { by } => format!("{REVIEW} by {by}"),
            Self::Carried { from, by } => {
                let short = from.get(..7).unwrap_or(from);
                format!("{REVIEW} by {by} on {short}, which loosened the same lines")
            }
            Self::Looser { found } => {
                format!("{} loosen a gate: needs the status {REVIEW}", found.len())
            }
        };
        // GitHub refuses a longer one.
        text.chars().take(140).collect()
    }
}

/// What the newest `gate-review` of a commit says.
#[derive(Debug, PartialEq, Eq)]
enum Review {
    /// None, or one that doesn't decide: pending, or a success from somebody who doesn't count.
    Missing,
    Accepted {
        by: String,
    },
    /// A failure or an error. It holds for the commit: an older acceptance no longer carries.
    Rejected,
}

/// What the check reads of the PR.
trait Pr {
    fn loosening(&self, commit: &str) -> Result<Loosening>;
    fn review(&self, commit: &str) -> Result<Review>;
}

/// The verdict on `head`. `earlier` are the PR's other commits, oldest first.
fn judge(pr: &impl Pr, head: &str, earlier: &[String], fork: bool) -> Result<Verdict> {
    let now = pr.loosening(head)?;
    if now.found.is_empty() {
        return Ok(Verdict::Tight);
    }
    if fork {
        return Ok(Verdict::Looser { found: now.found });
    }
    match pr.review(head)? {
        Review::Accepted { by } => return Ok(Verdict::Reviewed { by }),
        Review::Rejected => return Ok(Verdict::Looser { found: now.found }),
        Review::Missing => {}
    }
    for commit in earlier.iter().rev().filter(|c| *c != head) {
        let Review::Accepted { by } = pr.review(commit)? else {
            continue;
        };
        if pr.loosening(commit)? == now {
            return Ok(Verdict::Carried {
                from: commit.clone(),
                by,
            });
        }
    }
    Ok(Verdict::Looser { found: now.found })
}

/// What the newest `gate-review` among these statuses, newest first, says.
fn review_of(statuses: &Value) -> Review {
    let Some(newest) = statuses
        .as_array()
        .and_then(|all| all.iter().find(|s| s["context"] == REVIEW))
    else {
        return Review::Missing;
    };
    let by = newest["creator"]["login"].as_str().unwrap_or_default();
    match newest["state"].as_str() {
        Some("success") if REVIEWERS.contains(&by) => Review::Accepted { by: by.to_owned() },
        // From anybody who may set a status: a "no" is safe to take from more people than a "yes".
        Some("failure" | "error") => Review::Rejected,
        _ => Review::Missing,
    }
}

/// The lines that a diff of git removes and adds, with the files they are in.
fn changed_lines(diff: &str) -> Vec<String> {
    diff.lines()
        .filter(|l| l.starts_with(['+', '-']))
        .map(str::to_owned)
        .collect()
}

/// What `commit` loosens against where it left `base`, in the checkout `dir`.
fn loosening_at(dir: &Path, base: &str, commit: &str) -> Result<Loosening> {
    let base = output_in(dir, "git", &["merge-base", base, commit])?;
    let files = Files {
        dir,
        base: &base,
        head: Some(commit),
    };
    let found = loosening::loosened(&files)?;
    if found.is_empty() {
        return Ok(Loosening {
            found,
            lines: vec![],
        });
    }
    let mut args = vec![
        "diff",
        "--no-color",
        "--no-ext-diff",
        "-U0",
        &base,
        commit,
        "--",
    ];
    let paths = loosening::paths(&found);
    args.extend(paths.iter().copied());
    let lines = changed_lines(&output_in(dir, "git", &args)?);
    Ok(Loosening { found, lines })
}

/// The PR as git and GitHub see it.
struct GitHub<'a> {
    repo: &'a str,
}

impl Pr for GitHub<'_> {
    fn loosening(&self, commit: &str) -> Result<Loosening> {
        loosening_at(Path::new("."), BASE_REF, commit)
    }

    fn review(&self, commit: &str) -> Result<Review> {
        let path = format!("repos/{}/commits/{commit}/statuses?per_page=100", self.repo);
        let text = output("gh", &["api", &path])?;
        let statuses: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        Ok(review_of(&statuses))
    }
}

/// Whether the run for the commit `event` is the one that checks the PR's `head`. Runs share a
/// concurrency group by commit, so a run for an older head must not write over the newest one.
fn moved(event: Option<&str>, head: &str) -> bool {
    event.is_some_and(|sha| sha != head)
}

/// Checks PR `number` and sets the status `loosening` on its last commit, if that is still `sha`
/// when given. Outside CI, it only says what it would set.
pub fn run(number: &str, sha: Option<&str>) -> Result {
    let number: u64 = number
        .parse()
        .map_err(|e| format!("not a PR number: {number}: {e}"))?;
    let repo = crate::ratchet::repo()?;
    let path = format!("repos/{repo}/pulls/{number}");
    let pr: Value = serde_json::from_str(&output("gh", &["api", &path])?)
        .map_err(|e| format!("{path}: {e}"))?;
    let head = pr["head"]["sha"].as_str().ok_or("a PR without a head")?;
    if moved(sha, head) {
        println!(
            "#{number} moved from {} to {head}: the run for {head} checks it",
            sha.unwrap_or_default()
        );
        return Ok(());
    }
    let base = pr["base"]["ref"].as_str().ok_or("a PR without a base")?;
    // A deleted fork has no repository: a fork all the same.
    let fork = pr["head"]["repo"]["full_name"].as_str() != Some(repo.as_str());
    output(
        "git",
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "origin",
            &format!("+refs/pull/{number}/head:{PR_REF}"),
            &format!("+refs/heads/{base}:{BASE_REF}"),
        ],
    )?;
    let commits = output(
        "gh",
        &[
            "api",
            "--paginate",
            &format!("{path}/commits?per_page=100"),
            "--jq",
            ".[].sha",
        ],
    )?;
    let earlier: Vec<String> = commits.lines().map(str::to_owned).collect();
    let verdict = judge(&GitHub { repo: &repo }, head, &earlier, fork)?;
    if let Verdict::Looser { found } = &verdict {
        println!("These loosen a gate:");
        for line in found {
            println!("  {line}");
        }
        if fork {
            println!("A PR from a fork can't get {REVIEW}.");
        }
    }
    let (state, description) = (verdict.state(), verdict.description());
    println!("#{number} {head}: {state}, {description}");
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        println!("not in CI: no status set");
        return Ok(());
    }
    let mut args = vec![
        "api".to_owned(),
        format!("repos/{repo}/statuses/{head}"),
        "-f".into(),
        format!("state={state}"),
        "-f".into(),
        format!("context={CONTEXT}"),
        "-f".into(),
        format!("description={description}"),
    ];
    if let (Ok(server), Ok(run)) = (
        std::env::var("GITHUB_SERVER_URL"),
        std::env::var("GITHUB_RUN_ID"),
    ) {
        args.extend([
            "-f".into(),
            format!("target_url={server}/{repo}/actions/runs/{run}"),
        ]);
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    output("gh", &args)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::json;

    use super::*;

    /// Each commit's loosening and reviewer.
    #[derive(Default)]
    struct Fake {
        loosening: BTreeMap<&'static str, Vec<&'static str>>,
        reviewer: BTreeMap<&'static str, &'static str>,
        rejected: BTreeSet<&'static str>,
    }

    impl Pr for Fake {
        fn loosening(&self, commit: &str) -> Result<Loosening> {
            let lines = self.loosening.get(commit).cloned().unwrap_or_default();
            Ok(Loosening {
                found: lines.iter().map(|_| "golden: changed".to_owned()).collect(),
                lines: lines.iter().map(|l| (*l).to_owned()).collect(),
            })
        }

        fn review(&self, commit: &str) -> Result<Review> {
            if self.rejected.contains(commit) {
                return Ok(Review::Rejected);
            }
            Ok(self
                .reviewer
                .get(commit)
                .map_or(Review::Missing, |by| Review::Accepted {
                    by: (*by).to_owned(),
                }))
        }
    }

    fn commits(all: &[&str]) -> Vec<String> {
        all.iter().map(|c| (*c).to_owned()).collect()
    }

    #[test]
    fn a_tight_pr_needs_no_review() {
        let fake = Fake::default();
        let verdict = judge(&fake, "b", &commits(&["a", "b"]), true).unwrap();
        assert_eq!(verdict, Verdict::Tight);
        assert_eq!(verdict.state(), "success");
    }

    #[test]
    fn a_looser_gate_needs_gate_review_on_the_commit() {
        let mut fake = Fake::default();
        fake.loosening.insert("b", vec!["+golden 2"]);
        let verdict = judge(&fake, "b", &commits(&["a", "b"]), false).unwrap();
        assert_eq!(
            verdict,
            Verdict::Looser {
                found: vec!["golden: changed".into()]
            }
        );
        assert_eq!(verdict.state(), "failure");
        assert!(verdict.description().contains(REVIEW));
        fake.reviewer.insert("b", "jbltx");
        let verdict = judge(&fake, "b", &commits(&["a", "b"]), false).unwrap();
        assert_eq!(verdict, Verdict::Reviewed { by: "jbltx".into() });
        assert_eq!(verdict.state(), "success");
        // Never for a fork.
        let verdict = judge(&fake, "b", &commits(&["a", "b"]), true).unwrap();
        assert_eq!(verdict.state(), "failure");
    }

    #[test]
    fn gate_review_carries_over_a_merge_of_main_that_loosens_the_same_lines() {
        let mut fake = Fake::default();
        fake.loosening.insert("a", vec!["+golden 1"]);
        fake.loosening.insert("b", vec!["+golden 2"]);
        fake.loosening.insert("merge", vec!["+golden 2"]);
        fake.reviewer.insert("a", "jbltx");
        fake.reviewer.insert("b", "github-actions[bot]");
        let all = commits(&["a", "b", "merge"]);
        let verdict = judge(&fake, "merge", &all, false).unwrap();
        assert_eq!(
            verdict,
            Verdict::Carried {
                from: "b".into(),
                by: "github-actions[bot]".into()
            }
        );
        assert_eq!(verdict.state(), "success");
        // A review of other lines doesn't count.
        fake.reviewer.remove("b");
        let verdict = judge(&fake, "merge", &all, false).unwrap();
        assert_eq!(verdict.state(), "failure");
        // Nor on a fork.
        fake.reviewer.insert("b", "jbltx");
        assert_eq!(
            judge(&fake, "merge", &all, true).unwrap().state(),
            "failure"
        );
    }

    #[test]
    fn a_rejection_on_the_head_beats_an_earlier_acceptance() {
        let mut fake = Fake::default();
        fake.loosening.insert("a", vec!["+golden 2"]);
        fake.loosening.insert("merge", vec!["+golden 2"]);
        fake.reviewer.insert("a", "jbltx");
        fake.rejected.insert("merge");
        let all = commits(&["a", "merge"]);
        let verdict = judge(&fake, "merge", &all, false).unwrap();
        assert_eq!(verdict.state(), "failure");
        // A rejected earlier commit carries nothing over either.
        fake.rejected.remove("merge");
        fake.reviewer.remove("a");
        fake.rejected.insert("a");
        assert_eq!(
            judge(&fake, "merge", &all, false).unwrap().state(),
            "failure"
        );
    }

    #[test]
    fn only_the_newest_gate_review_of_the_owner_or_the_bot_counts() {
        let status = |context: &str, state: &str, by: &str| json!({"context": context, "state": state, "creator": {"login": by}});
        let accepts = json!([
            status("review", "success", "x"),
            status(REVIEW, "success", "jbltx"),
            status(REVIEW, "failure", "jbltx"),
        ]);
        assert_eq!(review_of(&accepts), Review::Accepted { by: "jbltx".into() });
        let withdrawn = json!([
            status(REVIEW, "failure", "jbltx"),
            status(REVIEW, "success", "jbltx"),
        ]);
        assert_eq!(review_of(&withdrawn), Review::Rejected);
        let error = json!([status(REVIEW, "error", "someone")]);
        assert_eq!(review_of(&error), Review::Rejected);
        let stranger = json!([status(REVIEW, "success", "someone")]);
        assert_eq!(review_of(&stranger), Review::Missing);
        let crew = json!([status(REVIEW, "success", "agents-crew-review[bot]")]);
        assert_eq!(
            review_of(&crew),
            Review::Accepted {
                by: "agents-crew-review[bot]".into()
            }
        );
        let other_app = json!([status(REVIEW, "success", "agents-crew-steward[bot]")]);
        assert_eq!(review_of(&other_app), Review::Missing);
        let pending = json!([status(REVIEW, "pending", "jbltx")]);
        assert_eq!(review_of(&pending), Review::Missing);
        assert_eq!(review_of(&json!([])), Review::Missing);
    }

    #[test]
    fn a_run_for_an_older_head_sets_nothing() {
        assert!(moved(Some("a"), "b"));
        assert!(!moved(Some("b"), "b"));
        assert!(!moved(None, "b"));
    }

    /// The folded text of a `key: >-` block in a workflow.
    fn folded<'a>(yml: &'a str, key: &str) -> String {
        let mut lines = yml.lines().skip_while(|l| l.trim() != format!("{key}: >-"));
        let first = lines.next().expect(key);
        let indent = first.len() - first.trim_start().len();
        lines
            .take_while(|l| l.len() - l.trim_start().len() > indent)
            .flat_map(str::split_whitespace)
            .collect::<Vec<&'a str>>()
            .join(" ")
    }

    /// GitHub blocks `pull_request_target` in public repositories: each run failed to start
    /// (#550). CI's runs start the check instead, with `main`'s code, as in main-green.yml.
    #[test]
    fn loosening_yml_follows_ci_runs() {
        let yml = include_str!("../../.github/workflows/loosening.yml");
        assert!(!yml.contains("pull_request_target:"), "{yml}");
        assert!(yml.contains("workflows: [CI, Base]"), "{yml}");
        // A rerun sends no `requested`, but ends with `completed`.
        assert!(yml.contains("types: [requested, completed]"), "{yml}");
        assert!(yml.contains("\n  status:\n"), "{yml}");
        let guard = folded(yml, "if");
        assert!(
            guard.contains("github.event.workflow_run.event == 'pull_request'"),
            "{guard}"
        );
        assert!(
            guard.contains("github.event.context == 'gate-review'"),
            "{guard}"
        );
        // Never the PR's code: xtask comes from `main`.
        assert!(
            yml.contains("ref: ${{ github.event.repository.default_branch }}"),
            "{yml}"
        );
        assert!(!yml.contains("head_branch"), "{yml}");
    }

    /// A fork's PR needs the status too, or it can never merge. The check reads its commits with
    /// git, so it can run for one, and `judge` never takes a `gate-review` for it.
    #[test]
    fn loosening_yml_checks_a_fork_pr() {
        let yml = include_str!("../../.github/workflows/loosening.yml");
        assert!(!folded(yml, "if").contains("head_repository"), "{yml}");
        // The PRs of a commit may miss a fork's: look among the open PRs.
        assert!(
            yml.contains(r#"gh api --paginate "repos/$GITHUB_REPOSITORY/pulls?state=open"#),
            "{yml}"
        );
        assert!(!yml.contains("commits/$SHA/pulls"), "{yml}");
    }

    /// A new base changes what a PR loosens but starts no CI run. base.yml runs for it, and the
    /// check follows its run. Its edits of the title or text must not start the check.
    #[test]
    fn a_new_base_starts_the_check() {
        let base = include_str!("../../.github/workflows/base.yml");
        assert_eq!(base.lines().next(), Some("name: Base"));
        assert!(
            base.contains("on:\n  pull_request:\n    types: [edited]\n"),
            "{base}"
        );
        assert!(
            base.contains("    if: github.event.changes.base\n"),
            "{base}"
        );
        // It runs as a PR's workflow: no token, and nothing of the PR.
        assert!(base.contains("\npermissions: {}\n"), "{base}");
        assert!(!base.contains("uses:"), "{base}");
        assert!(!base.contains("cargo"), "{base}");
        // A run whose job was skipped ends, but not green.
        let yml = include_str!("../../.github/workflows/loosening.yml");
        assert!(
            folded(yml, "if").contains(
                "(github.event.workflow_run.name == 'CI' \
                 || github.event.workflow_run.conclusion == 'success')"
            ),
            "{yml}"
        );
    }

    /// Concurrency keyed by the head commit, at the workflow level as in main-green.yml (a job-level
    /// group made every PR run fail to start). A run that sets nothing gets a group of its own, by
    /// the job's condition, so it can't cancel a run, and a CI run and a status run of one commit
    /// share one.
    #[test]
    fn loosening_yml_serializes_runs_of_one_commit() {
        let yml = include_str!("../../.github/workflows/loosening.yml");
        let (_, job) = yml.split_once("\njobs:\n").unwrap();
        assert!(
            !job.lines()
                .any(|l| l.trim_start().starts_with("concurrency:")),
            "concurrency belongs to the workflow"
        );
        let sha = "github.event.workflow_run.head_sha || github.event.sha";
        assert_eq!(
            folded(yml, "group"),
            format!(
                "loosening-${{{{ ({}) && ({sha}) || github.run_id }}}}",
                folded(yml, "if")
            )
        );
        assert!(yml.contains("cancel-in-progress: true"), "{yml}");
        // Every step names this run's commit: the PRs whose head it still is, the check that skips
        // a PR that moved on, and the red status when the check fails.
        let shas = yml
            .lines()
            .filter(|l| l.trim_start().starts_with("SHA:"))
            .collect::<Vec<_>>();
        assert_eq!(shas.len(), 3, "{shas:?}");
        assert!(
            shas.iter()
                .all(|l| l.trim() == format!("SHA: ${{{{ {sha} }}}}"))
        );
        assert!(yml.contains(".head.sha == env.SHA"), "{yml}");
        assert!(
            yml.contains(r#"cargo xtask loosening "$n" "$SHA""#),
            "{yml}"
        );
        assert!(yml.contains(r#"statuses/$SHA""#), "{yml}");
        assert!(!yml.contains("pulls/$n"), "{yml}");
    }

    #[test]
    fn the_same_change_at_other_lines_is_the_same() {
        let at = |line: u32| {
            format!(
                "diff --git a/g b/g\nindex 1..{line} 100644\n--- a/g\n+++ b/g\n@@ -{line} +{line} @@\n-\"a\": 1\n+\"a\": 2\n"
            )
        };
        assert_eq!(changed_lines(&at(3)), changed_lines(&at(30)));
        assert_eq!(
            changed_lines(&at(3)),
            ["--- a/g", "+++ b/g", "-\"a\": 1", "+\"a\": 2"]
        );
    }

    #[test]
    fn the_description_fits() {
        let verdict = Verdict::Carried {
            from: "0123456789abcdef".into(),
            by: "x".repeat(200),
        };
        assert_eq!(verdict.description().chars().count(), 140);
        let short = Verdict::Carried {
            from: "0123456789".into(),
            by: "jbltx".into(),
        };
        let said = short.description();
        assert!(said.contains("on 0123456,"), "{said}");
    }

    /// A repository where `main` and a PR branch both went on, and the PR merged `main` in.
    #[test]
    fn a_merge_of_main_keeps_what_the_pr_loosens() {
        let dir = crate::run::target()
            .unwrap()
            .join("tmp")
            .join("gate-review-merge");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("gates/golden")).unwrap();
        let git = |args: &[&str]| output_in(&dir, "git", args).unwrap();
        let commit = |file: &str, text: &str| {
            std::fs::write(dir.join(file), text).unwrap();
            git(&["add", file]);
            git(&["commit", "--quiet", "-m", file]);
            git(&["rev-parse", "HEAD"])
        };
        git(&["init", "--quiet", "-b", "main"]);
        git(&["config", "user.name", "a"]);
        git(&["config", "user.email", "a@example.com"]);
        let hashes = "gates/golden/hashes.json";
        commit(hashes, "{\n\"a\": 1,\n\"b\": 1,\n\"c\": 1\n}\n");
        git(&["switch", "--quiet", "-c", "pr"]);
        let reviewed = commit(hashes, "{\n\"a\": 1,\n\"b\": 1,\n\"c\": 2\n}\n");
        git(&["switch", "--quiet", "main"]);
        // `main` changes the same file elsewhere, and another one.
        commit(hashes, "{\n\"z\": 0,\n\"a\": 1,\n\"b\": 1,\n\"c\": 1\n}\n");
        commit("other", "1\n");
        git(&["switch", "--quiet", "pr"]);
        git(&["merge", "--quiet", "--no-edit", "main"]);
        let merged = git(&["rev-parse", "HEAD"]);
        let before = loosening_at(&dir, "main", &reviewed).unwrap();
        assert_eq!(before.found, [format!("{hashes}: changed")]);
        assert_eq!(loosening_at(&dir, "main", &merged).unwrap(), before);
        // A new change to the hashes needs a new review.
        let again = commit(hashes, "{\n\"z\": 0,\n\"a\": 1,\n\"b\": 2,\n\"c\": 2\n}\n");
        assert_ne!(loosening_at(&dir, "main", &again).unwrap(), before);
        // Nothing loosened at all on `main`.
        let main = git(&["rev-parse", "main"]);
        assert_eq!(
            loosening_at(&dir, "main", &main).unwrap(),
            Loosening {
                found: vec![],
                lines: vec![]
            }
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
