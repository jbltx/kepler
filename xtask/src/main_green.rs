//! The status `main-green` on open PRs: a PR merges only while the newest CI run on `main` passed.
//!
//! Two green PRs can still break `main` together, and a PR that merges on top of a red `main` hides
//! the break (#437 on #435). The ruleset of `main` requires this status. The workflow
//! `main-green.yml` runs this when a CI run on `main` starts or ends, and on each push to a PR.
//! A commit made with the job's token starts no run, such as a baselines PR's, so the newest run
//! decides, not the newest commit.

use serde_json::Value;

use crate::{Result, ratchet::repo, run::output};

const CONTEXT: &str = "main-green";

/// Sets the status on `head`, or on every open PR's head.
pub fn run(head: Option<&str>) -> Result {
    let repo = repo()?;
    let runs = output(
        "gh",
        &[
            "api",
            &format!(
                "repos/{repo}/actions/workflows/ci.yml/runs?branch=main&event=push&per_page=1"
            ),
        ],
    )?;
    let status = status(&runs)?;
    let heads = match head {
        Some(head) => vec![head.to_owned()],
        None => heads(&output(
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
                "headRefOid",
            ],
        )?)?,
    };
    println!("{}: {}", status.state, status.description);
    for head in heads {
        output(
            "gh",
            &[
                "api",
                &format!("repos/{repo}/statuses/{head}"),
                "-f",
                &format!("state={}", status.state),
                "-f",
                &format!("context={CONTEXT}"),
                "-f",
                &format!("description={}", status.description),
                "-f",
                &format!("target_url={}", status.url),
            ],
        )?;
        println!("  {head}");
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Status {
    state: &'static str,
    description: String,
    url: String,
}

/// What the newest run on `main` means for a PR, from the API's list of runs, newest first.
fn status(runs: &str) -> Result<Status> {
    let runs: Value = serde_json::from_str(runs).map_err(|e| format!("CI runs: {e}"))?;
    let Some(run) = runs["workflow_runs"]
        .as_array()
        .and_then(|runs| runs.first())
    else {
        return Ok(Status {
            state: "failure",
            description: "no CI run on main".into(),
            url: String::new(),
        });
    };
    let text = |key: &str| run[key].as_str().unwrap_or_default();
    let commit: String = text("head_sha").chars().take(7).collect();
    let url = text("html_url").to_owned();
    // A run that hasn't ended may still turn red: wait, but don't fail.
    let (state, description) = match (text("status"), text("conclusion")) {
        ("completed", "success") => ("success", format!("main is green at {commit}")),
        ("completed", conclusion) => (
            "failure",
            format!("main is red at {commit} ({conclusion}): fix it first"),
        ),
        _ => ("pending", format!("CI still runs on main at {commit}")),
    };
    Ok(Status {
        state,
        description,
        url,
    })
}

/// The head commits, from `gh pr list --json headRefOid`. Every PR, also one stacked on another
/// branch: GitHub moves it to `main` when the one below merges, without a new push.
fn heads(list: &str) -> Result<Vec<String>> {
    let list: Value = serde_json::from_str(list).map_err(|e| format!("gh pr list: {e}"))?;
    let list = list.as_array().ok_or("gh pr list gave no list")?;
    list.iter()
        .map(|pr| {
            pr["headRefOid"]
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| format!("a PR without a head: {pr}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(status: &str, conclusion: Option<&str>) -> String {
        serde_json::json!({ "workflow_runs": [{
            "head_sha": "0123456789abcdef",
            "html_url": "https://github.com/o/r/actions/runs/1",
            "status": status,
            "conclusion": conclusion,
        }, {
            "head_sha": "fedcba9876543210",
            "status": "completed",
            "conclusion": "success",
        }]})
        .to_string()
    }

    #[test]
    fn only_a_green_newest_run_lets_a_pr_merge() {
        let green = status(&runs("completed", Some("success"))).unwrap();
        assert_eq!(
            green,
            Status {
                state: "success",
                description: "main is green at 0123456".into(),
                url: "https://github.com/o/r/actions/runs/1".into(),
            }
        );
        for conclusion in ["failure", "cancelled", "timed_out"] {
            let red = status(&runs("completed", Some(conclusion))).unwrap();
            assert_eq!(red.state, "failure", "{conclusion}");
            assert!(red.description.contains(conclusion), "{red:?}");
        }
        // The run before it was green, but the newest one decides.
        for running in ["requested", "queued", "in_progress", "waiting"] {
            assert_eq!(status(&runs(running, None)).unwrap().state, "pending");
        }
    }

    #[test]
    fn no_run_on_main_is_red() {
        let none = status(r#"{"total_count": 0, "workflow_runs": []}"#).unwrap();
        assert_eq!(none.state, "failure");
        assert!(status("not json").is_err());
    }

    #[test]
    fn every_open_pr_gets_it() {
        let list = r#"[{"headRefOid": "abc"}, {"headRefOid": "def"}]"#;
        assert_eq!(heads(list).unwrap(), ["abc", "def"]);
        assert!(heads(r#"[{"number": 1}]"#).is_err());
        assert!(heads("{}").is_err());
    }

    /// A newer run must not cancel one on `main`, or that commit is never tested alone, and the
    /// status would follow a run that never ends green.
    #[test]
    fn ci_never_cancels_a_run_on_main() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        let group = ci
            .lines()
            .skip_while(|line| *line != "concurrency:")
            .find_map(|line| line.trim().strip_prefix("group:"))
            .expect("ci.yml has a concurrency group");
        assert!(
            group.contains("github.event_name == 'pull_request' && github.ref || github.run_id"),
            "only a PR's runs share a group: {group}"
        );
    }

    /// The workflow follows the runs of this very workflow, by its name.
    #[test]
    fn the_workflow_follows_ci() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        let green = include_str!("../../.github/workflows/main-green.yml");
        let name = ci
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("name: "));
        assert_eq!(name, Some("CI"));
        assert!(green.contains("workflows: [CI]"), "{green}");
        assert!(green.contains("cargo xtask main-green"), "{green}");
    }
}
