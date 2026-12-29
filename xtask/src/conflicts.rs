//! Flags open PRs that have auto-merge on but conflict with `main` (#676).
//!
//! The coordinator turns on auto-merge once a PR has `review`. A later merge into `main` can make
//! the PR conflict. GitHub then runs no CI on it and never merges it, yet auto-merge stays on and
//! the PR looks done (#649, #637, #672). The workflow `conflicts.yml` runs this after each push to
//! `main`, and again when `main`'s CI ends. For each such PR it:
//! - keeps auto-merge on: the review still holds, only the branch is behind;
//! - sets the status `conflict` to pending on the head, so it shows in the PR's checks;
//! - posts one comment per head commit that says to run `cargo xtask update <n>`.
//!
//! The status turns green again once GitHub reports the same head as mergeable. A new head, the
//! usual way out, has no status `conflict` at all, and the ruleset doesn't require it.
//!
//! It doesn't run `cargo xtask update` itself. A push with the workflow's token starts no CI, so
//! the new head would never get `gate`. That needs a token of the coordinator in a secret.

use std::time::Duration;

use serde_json::Value;

use crate::{Result, ratchet::repo, run::output};

pub const CONTEXT: &str = "conflict";
/// Starts the comment, with the head after it: one comment per head.
const MARK: &str = "<!-- kepler-conflict ";
/// GitHub works out `mergeable` only when somebody asks, so right after a push it says `UNKNOWN`.
const TRIES: u32 = 6;
const WAIT: Duration = Duration::from_secs(20);

/// An open PR, as `gh pr list` gives it.
#[derive(Debug, PartialEq)]
struct Pr {
    number: u64,
    head: String,
    auto_merge: bool,
    mergeable: Mergeable,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Mergeable {
    Yes,
    Conflicting,
    Unknown,
}

/// What to do about one PR.
#[derive(Debug, PartialEq)]
enum Act {
    /// Conflicts: the status `conflict` pending, and the comment unless it has one for this head.
    Flag,
    /// Mergeable: a pending `conflict` on its head, from an earlier run, turns green.
    Clear,
    /// Without auto-merge, nobody thinks it is done. `UNKNOWN` waits for the next run.
    Nothing,
}

pub fn run() -> Result {
    let repo = repo()?;
    let mut prs = vec![];
    for attempt in 1..=TRIES {
        prs = list(&output(
            "gh",
            &[
                "pr",
                "list",
                "--repo",
                &repo,
                "--state",
                "open",
                "--limit",
                "1000",
                "--json",
                "number,headRefOid,mergeable,autoMergeRequest",
            ],
        )?)?;
        let unknown = prs
            .iter()
            .filter(|pr| pr.auto_merge && pr.mergeable == Mergeable::Unknown)
            .count();
        if unknown == 0 || attempt == TRIES {
            break;
        }
        println!("GitHub still works out {unknown} PRs, asking again soon");
        std::thread::sleep(WAIT);
    }
    for pr in &prs {
        match act(pr) {
            Act::Nothing => {}
            Act::Flag => flag(&repo, pr)?,
            Act::Clear => clear(&repo, pr)?,
        }
    }
    Ok(())
}

fn flag(repo: &str, pr: &Pr) -> Result {
    let Pr { number, head, .. } = pr;
    set_status(
        repo,
        head,
        "pending",
        &format!("conflicts with main: run cargo xtask update {number}"),
    )?;
    let bodies = output(
        "gh",
        &[
            "api",
            "--paginate",
            &format!("repos/{repo}/issues/{number}/comments?per_page=100"),
            "--jq",
            ".[].body | @json",
        ],
    )?;
    if commented(&bodies, head)? {
        println!("#{number}: conflicts, already said for {head}");
        return Ok(());
    }
    output(
        "gh",
        &[
            "pr",
            "comment",
            &number.to_string(),
            "--repo",
            repo,
            "--body",
            &comment(*number, head),
        ],
    )?;
    println!("#{number}: conflicts, commented on {head}");
    Ok(())
}

fn clear(repo: &str, pr: &Pr) -> Result {
    let statuses = output(
        "gh",
        &[
            "api",
            &format!("repos/{repo}/commits/{}/statuses?per_page=100", pr.head),
        ],
    )?;
    if pending(&statuses)? {
        set_status(repo, &pr.head, "success", "merges with main again")?;
        println!("#{}: merges again", pr.number);
    }
    Ok(())
}

fn set_status(repo: &str, head: &str, state: &str, description: &str) -> Result {
    output(
        "gh",
        &[
            "api",
            &format!("repos/{repo}/statuses/{head}"),
            "-f",
            &format!("state={state}"),
            "-f",
            &format!("context={CONTEXT}"),
            "-f",
            &format!("description={description}"),
        ],
    )
    .map(drop)
}

fn act(pr: &Pr) -> Act {
    match (pr.auto_merge, pr.mergeable) {
        (true, Mergeable::Conflicting) => Act::Flag,
        // Without auto-merge too: a status from before it was turned off stays on the head.
        (_, Mergeable::Yes) => Act::Clear,
        _ => Act::Nothing,
    }
}

/// The PRs, from `gh pr list --json number,headRefOid,mergeable,autoMergeRequest`.
fn list(json: &str) -> Result<Vec<Pr>> {
    let list: Value = serde_json::from_str(json).map_err(|e| format!("gh pr list: {e}"))?;
    let list = list.as_array().ok_or("gh pr list gave no list")?;
    list.iter()
        .map(|pr| {
            Ok(Pr {
                number: pr["number"]
                    .as_u64()
                    .ok_or_else(|| format!("a PR without a number: {pr}"))?,
                head: pr["headRefOid"]
                    .as_str()
                    .ok_or_else(|| format!("a PR without a head: {pr}"))?
                    .to_owned(),
                auto_merge: !pr["autoMergeRequest"].is_null(),
                mergeable: match pr["mergeable"].as_str() {
                    Some("MERGEABLE") => Mergeable::Yes,
                    Some("CONFLICTING") => Mergeable::Conflicting,
                    _ => Mergeable::Unknown,
                },
            })
        })
        .collect()
}

fn comment(number: u64, head: &str) -> String {
    format!(
        "{MARK}{head} -->\nThis PR conflicts with `main` at {head}, so CI doesn't run and GitHub \
         won't merge it. Auto-merge stays on.\n\nRun `cargo xtask update {number}`. It merges \
         `main` and pushes if only `Cargo.lock` or lines added to the root `Cargo.toml` \
         conflict. Otherwise it names the files to merge by hand. The new head needs the \
         status `review` again."
    )
}

/// Whether one of the comments, each a JSON string on its own line, is ours for this head.
fn commented(bodies: &str, head: &str) -> Result<bool> {
    let ours = format!("{MARK}{head} -->");
    for line in bodies.lines().filter(|line| !line.trim().is_empty()) {
        let body: String = serde_json::from_str(line).map_err(|e| format!("a comment: {e}"))?;
        if body.starts_with(&ours) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the newest `conflict` on a commit, from the API's list of its statuses, newest first,
/// is pending.
fn pending(statuses: &str) -> Result<bool> {
    let statuses: Value = serde_json::from_str(statuses).map_err(|e| format!("statuses: {e}"))?;
    let statuses = statuses.as_array().ok_or("statuses: not a list")?;
    Ok(statuses
        .iter()
        .find(|s| s["context"] == CONTEXT)
        .is_some_and(|s| s["state"] == "pending"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKFLOW: &str = include_str!("../../.github/workflows/conflicts.yml");

    fn pr(auto_merge: bool, mergeable: Mergeable) -> Pr {
        Pr {
            number: 7,
            head: "abc".into(),
            auto_merge,
            mergeable,
        }
    }

    #[test]
    fn reads_the_list() {
        let json = r#"[
            {"number": 1, "headRefOid": "a", "mergeable": "CONFLICTING",
             "autoMergeRequest": {"mergeMethod": "SQUASH"}},
            {"number": 2, "headRefOid": "b", "mergeable": "MERGEABLE", "autoMergeRequest": null},
            {"number": 3, "headRefOid": "c", "mergeable": "UNKNOWN"}
        ]"#;
        let prs = list(json).unwrap();
        assert_eq!(
            prs,
            [
                Pr {
                    number: 1,
                    head: "a".into(),
                    auto_merge: true,
                    mergeable: Mergeable::Conflicting
                },
                Pr {
                    number: 2,
                    head: "b".into(),
                    auto_merge: false,
                    mergeable: Mergeable::Yes
                },
                Pr {
                    number: 3,
                    head: "c".into(),
                    auto_merge: false,
                    mergeable: Mergeable::Unknown
                },
            ]
        );
        assert!(list(r#"[{"headRefOid": "a"}]"#).is_err());
        assert!(list(r#"[{"number": 1}]"#).is_err());
        assert!(list("{}").is_err());
        assert!(list("not json").is_err());
    }

    #[test]
    fn only_a_conflicting_pr_with_auto_merge_is_flagged() {
        assert_eq!(act(&pr(true, Mergeable::Conflicting)), Act::Flag);
        assert_eq!(act(&pr(false, Mergeable::Conflicting)), Act::Nothing);
        // GitHub hasn't worked it out yet: the next run asks again.
        assert_eq!(act(&pr(true, Mergeable::Unknown)), Act::Nothing);
        assert_eq!(act(&pr(true, Mergeable::Yes)), Act::Clear);
        assert_eq!(act(&pr(false, Mergeable::Yes)), Act::Clear);
    }

    #[test]
    fn one_comment_per_head() {
        let ours = serde_json::to_string(&comment(7, "abc")).unwrap();
        let other = serde_json::to_string(&comment(7, "abd")).unwrap();
        let theirs = serde_json::to_string("LGTM\nsee <!-- kepler-conflict abc -->").unwrap();
        assert!(commented(&format!("{theirs}\n{ours}\n"), "abc").unwrap());
        assert!(!commented(&format!("{theirs}\n{other}"), "abc").unwrap());
        // A head that starts like another one is not that one.
        assert!(!commented(&ours, "ab").unwrap());
        assert!(!commented("", "abc").unwrap());
        assert!(commented("not json", "abc").is_err());
    }

    #[test]
    fn the_comment_names_the_command() {
        let text = comment(649, "0123abc");
        assert!(
            text.starts_with("<!-- kepler-conflict 0123abc -->\n"),
            "{text}"
        );
        assert!(text.contains("`cargo xtask update 649`"), "{text}");
        assert!(text.contains("Auto-merge stays on"), "{text}");
    }

    #[test]
    fn only_a_pending_newest_status_is_cleared() {
        let pending = |list: &[(&str, &str)]| {
            let list: Vec<_> = list
                .iter()
                .map(|(context, state)| serde_json::json!({ "context": context, "state": state }))
                .collect();
            super::pending(&Value::Array(list).to_string()).unwrap()
        };
        assert!(pending(&[("gate", "success"), ("conflict", "pending")]));
        assert!(!pending(&[
            ("conflict", "success"),
            ("conflict", "pending")
        ]));
        assert!(!pending(&[("gate", "pending")]));
        assert!(!pending(&[]));
        assert!(super::pending("{}").is_err());
    }

    /// The review still holds after `cargo xtask update`, so auto-merge must stay on.
    #[test]
    fn auto_merge_stays_on() {
        let source = include_str!("conflicts.rs");
        let disable = ["--disable", "-auto"].concat();
        assert!(!WORKFLOW.contains(&disable), "{WORKFLOW}");
        assert!(!source.contains(&disable));
    }

    #[test]
    fn the_workflow_runs_after_main_moves_and_after_its_ci() {
        assert!(WORKFLOW.contains("branches: [main]"), "{WORKFLOW}");
        // No schedule: GitHub delays and skips those. CI on main ending gives a settled `mergeable`.
        assert!(!WORKFLOW.contains("schedule:"), "{WORKFLOW}");
        assert!(WORKFLOW.contains("workflow_run:"), "{WORKFLOW}");
        assert!(
            WORKFLOW.contains("- run: cargo xtask conflicts\n"),
            "{WORKFLOW}"
        );
        assert!(WORKFLOW.contains("statuses: write"), "{WORKFLOW}");
        assert!(WORKFLOW.contains("pull-requests: write"), "{WORKFLOW}");
        // Two runs at once could both comment on the same head.
        assert!(WORKFLOW.contains("group: conflicts\n"), "{WORKFLOW}");
        assert!(!WORKFLOW.contains("pull_request_target"), "{WORKFLOW}");
    }
}
