//! The status `main-green` on open PRs: a PR merges only while the newest CI run on `main` passed.
//!
//! Two green PRs can still break `main` together, and a PR that merges on top of a red `main` hides
//! the break (#437 on #435). The ruleset of `main` requires this status. The workflow
//! `main-green.yml` runs this when a CI run on `main` starts or ends, when a PR's CI run starts, so
//! that its new head gets the status, and by hand. Not from `pull_request_target`: GitHub blocks it
//! in public repositories (#550).
//! A commit made with the job's token starts no run, such as a baselines PR's, so the newest run
//! decides, not the newest commit.
//!
//! A red `main` is fixed forward, and that fix must merge on a red `main`. The coordinator marks its
//! last commit with the status `fix-forward`, then runs the workflow by hand:
//! `gh workflow run main-green.yml`. Only the owner or this repo's bot counts, as for `gate-review`.

use serde_json::Value;

use crate::{Result, ratchet::repo, run::output};

const CONTEXT: &str = "main-green";
/// The status that lets one PR merge on a red `main`: the fix.
const FIX_FORWARD: &str = "fix-forward";
/// Who may set `fix-forward`: the owner, or this repo's bot. As in ci.yml for `gate-review`.
const TRUSTED: [&str; 2] = ["jbltx", "github-actions[bot]"];

/// Sets the status on every open PR's head. Always all of them: the workflow runs one of these at a
/// time, so a newer observation of `main` is never overwritten by an older one.
pub fn run() -> Result {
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
    let main = status(&runs)?;
    let heads = heads(&output(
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
    )?)?;
    println!("{}: {}", main.state, main.description);
    for head in heads {
        // Only a red or running `main` needs to know: a green one lets every PR merge.
        let fix = main.state != "success"
            && fix_forward(&output(
                "gh",
                &[
                    "api",
                    &format!("repos/{repo}/commits/{head}/statuses?per_page=100"),
                ],
            )?)?;
        let status = for_head(&main, fix);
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
        println!("  {head}: {}", status.state);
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

/// What `main` means for one PR: a fix forward merges while `main` is red, or no fix could.
fn for_head(main: &Status, fix_forward: bool) -> Status {
    if !fix_forward || main.state == "success" {
        return Status {
            state: main.state,
            description: main.description.clone(),
            url: main.url.clone(),
        };
    }
    Status {
        state: "success",
        description: format!("a fix forward: {}", main.description),
        url: main.url.clone(),
    }
}

/// Whether the newest `fix-forward` on a commit, from the API's list of its statuses, newest first,
/// is a success from someone trusted. Anyone with write access can set a status.
fn fix_forward(statuses: &str) -> Result<bool> {
    let statuses: Value = serde_json::from_str(statuses).map_err(|e| format!("statuses: {e}"))?;
    let statuses = statuses.as_array().ok_or("statuses: not a list")?;
    let Some(newest) = statuses.iter().find(|s| s["context"] == FIX_FORWARD) else {
        return Ok(false);
    };
    let creator = newest["creator"]["login"].as_str().unwrap_or_default();
    Ok(newest["state"] == "success" && TRUSTED.contains(&creator))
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

    fn red() -> Status {
        status(&runs("completed", Some("failure"))).unwrap()
    }

    #[test]
    fn a_fix_forward_merges_on_a_red_main() {
        let fix = for_head(&red(), true);
        assert_eq!(fix.state, "success");
        assert!(
            fix.description.starts_with("a fix forward: main is red"),
            "{fix:?}"
        );
        assert_eq!(for_head(&red(), false), red());
        let running = status(&runs("in_progress", None)).unwrap();
        assert_eq!(for_head(&running, true).state, "success");
        assert_eq!(for_head(&running, false).state, "pending");
        let green = status(&runs("completed", Some("success"))).unwrap();
        assert_eq!(for_head(&green, true), green);
    }

    #[test]
    fn only_a_trusted_newest_fix_forward_counts() {
        let statuses = |list: &[(&str, &str, &str)]| {
            let list: Vec<_> = list
                .iter()
                .map(|(context, state, login)| {
                    serde_json::json!({
                        "context": context, "state": state, "creator": { "login": login },
                    })
                })
                .collect();
            fix_forward(&Value::Array(list).to_string()).unwrap()
        };
        assert!(statuses(&[
            ("review", "success", "jbltx"),
            ("fix-forward", "success", "jbltx"),
        ]));
        assert!(statuses(&[(
            "fix-forward",
            "success",
            "github-actions[bot]"
        )]));
        assert!(!statuses(&[("fix-forward", "success", "someone")]));
        // Newest first: a later failure takes it back.
        assert!(!statuses(&[
            ("fix-forward", "failure", "jbltx"),
            ("fix-forward", "success", "jbltx"),
        ]));
        assert!(!statuses(&[(
            "main-green",
            "success",
            "github-actions[bot]"
        )]));
        assert!(!statuses(&[]));
        assert!(fix_forward("{}").is_err());
    }

    /// The text of a folded `key: >-` block in a workflow, its whitespace collapsed.
    fn folded(workflow: &str, key: &str) -> String {
        let mut lines = workflow
            .lines()
            .skip_while(|line| line.trim() != format!("{key}: >-"));
        let head = lines.next().expect(key);
        let indent = head.len() - head.trim_start().len();
        lines
            .take_while(|line| line.len() - line.trim_start().len() > indent)
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Writers of the same status must not race: an older run could overwrite a newer one's.
    #[test]
    fn one_run_at_a_time_sets_every_status() {
        let green = include_str!("../../.github/workflows/main-green.yml");
        let guard = folded(green, "if");
        assert!(
            guard.starts_with("github.event_name != 'workflow_run'"),
            "{guard}"
        );
        // A skipped run, for a fork's branch named `main`, must not cancel one that sets statuses.
        assert_eq!(
            folded(green, "group"),
            format!("main-green-${{{{ ({guard}) && 'all' || github.run_id }}}}")
        );
        assert!(green.contains("cancel-in-progress: true"), "{green}");
        assert!(!green.contains("--head"), "{green}");
        assert!(green.contains("- run: cargo xtask main-green\n"), "{green}");
        // A rerun on `main` sends no `requested`: the old green must turn pending all the same.
        assert!(
            green.contains("types: [requested, in_progress, completed]"),
            "{green}"
        );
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

    /// GitHub blocks `pull_request_target` in public repositories: each run failed to start
    /// (#550).
    #[test]
    fn no_pull_request_target() {
        let green = include_str!("../../.github/workflows/main-green.yml");
        assert!(!green.contains("pull_request_target"), "{green}");
    }

    /// A PR's new head needs the status at once, not at the next CI run on `main`. Each new head
    /// starts a CI run, which sends `requested`.
    #[test]
    fn a_new_pr_head_gets_the_status() {
        let green = include_str!("../../.github/workflows/main-green.yml");
        assert!(!green.contains("branches: [main]"), "{green}");
        let guard = folded(green, "if");
        assert!(
            guard.contains(
                "(github.event.workflow_run.event == 'pull_request' && \
                 github.event.action == 'requested')"
            ),
            "{guard}"
        );
        // Without the filter on the branch, the guard keeps a push to a fork's `main` out.
        assert!(
            guard.contains("github.event.workflow_run.head_branch == 'main'"),
            "{guard}"
        );
    }
}
