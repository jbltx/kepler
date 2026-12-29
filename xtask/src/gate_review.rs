//! The check `loosening` of a PR, apart from the gate. The workflow loosening.yml runs it on each
//! push and on each status `gate-review`, so that setting the status turns the check green without
//! a new run of the gate.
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
/// Only these count, and never for a fork.
const REVIEWERS: [&str; 2] = ["jbltx", "github-actions[bot]"];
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

/// What the check reads of the PR.
trait Pr {
    fn loosening(&self, commit: &str) -> Result<Loosening>;
    /// Who accepted a looser gate on this commit, if the newest `gate-review` does so.
    fn reviewer(&self, commit: &str) -> Result<Option<String>>;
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
    if let Some(by) = pr.reviewer(head)? {
        return Ok(Verdict::Reviewed { by });
    }
    for commit in earlier.iter().rev().filter(|c| *c != head) {
        let Some(by) = pr.reviewer(commit)? else {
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

/// Who set the newest `gate-review` among these statuses, newest first, if it accepts.
fn accepted(statuses: &Value) -> Option<String> {
    let newest = statuses
        .as_array()?
        .iter()
        .find(|s| s["context"] == REVIEW)?;
    let by = newest["creator"]["login"].as_str()?;
    (newest["state"] == "success" && REVIEWERS.contains(&by)).then(|| by.to_owned())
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

    fn reviewer(&self, commit: &str) -> Result<Option<String>> {
        let path = format!("repos/{}/commits/{commit}/statuses?per_page=100", self.repo);
        let text = output("gh", &["api", &path])?;
        let statuses: Value = serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))?;
        Ok(accepted(&statuses))
    }
}

/// Checks PR `number` and sets the status `loosening` on its last commit. Outside CI, it only says
/// what it would set.
pub fn run(number: &str) -> Result {
    let number: u64 = number
        .parse()
        .map_err(|e| format!("not a PR number: {number}: {e}"))?;
    let repo = crate::ratchet::repo()?;
    let path = format!("repos/{repo}/pulls/{number}");
    let pr: Value = serde_json::from_str(&output("gh", &["api", &path])?)
        .map_err(|e| format!("{path}: {e}"))?;
    let head = pr["head"]["sha"].as_str().ok_or("a PR without a head")?;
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
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    /// Each commit's loosening and reviewer.
    #[derive(Default)]
    struct Fake {
        loosening: BTreeMap<&'static str, Vec<&'static str>>,
        reviewer: BTreeMap<&'static str, &'static str>,
    }

    impl Pr for Fake {
        fn loosening(&self, commit: &str) -> Result<Loosening> {
            let lines = self.loosening.get(commit).cloned().unwrap_or_default();
            Ok(Loosening {
                found: lines.iter().map(|_| "golden: changed".to_owned()).collect(),
                lines: lines.iter().map(|l| (*l).to_owned()).collect(),
            })
        }

        fn reviewer(&self, commit: &str) -> Result<Option<String>> {
            Ok(self.reviewer.get(commit).map(|by| (*by).to_owned()))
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
    fn only_the_newest_gate_review_of_the_owner_or_the_bot_counts() {
        let status = |context: &str, state: &str, by: &str| json!({"context": context, "state": state, "creator": {"login": by}});
        let accepts = json!([
            status("review", "success", "x"),
            status(REVIEW, "success", "jbltx"),
            status(REVIEW, "failure", "jbltx"),
        ]);
        assert_eq!(accepted(&accepts), Some("jbltx".into()));
        let withdrawn = json!([
            status(REVIEW, "failure", "jbltx"),
            status(REVIEW, "success", "jbltx"),
        ]);
        assert_eq!(accepted(&withdrawn), None);
        let stranger = json!([status(REVIEW, "success", "someone")]);
        assert_eq!(accepted(&stranger), None);
        assert_eq!(accepted(&json!([])), None);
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
