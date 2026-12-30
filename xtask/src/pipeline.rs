//! The labels of the agent pipeline that need no agent (decision 0009, #685).
//!
//! `.github/workflows/pipeline.yml` runs these on events, never on a schedule:
//! - `sync`, after each push to `main` and when `main`'s CI ends: each open PR into `main` that is
//!   behind gets `main` merged in by `cargo xtask update`, without Clippy and coverage, since CI
//!   checks the new head. A real conflict gets `needs-merge` and one comment per head that names
//!   the files. In a stack, that is the PR whose branch conflicts, which can be one below. This
//!   replaces the conflict check of #680, and it doesn't need GitHub's `mergeable`,
//!   which is often still unknown right after a merge.
//! - `gate`, when CI ends on a PR: a red `gate` sets `needs-fix`, with one comment per head that
//!   names the parts that failed. A green one removes it. `sync` and `review` also remove it from a
//!   PR whose head is newer than the one it failed on: such a head may never get a `gate`.
//! - `review`, on each push to a PR and when a review record is posted: a PR without a valid record
//!   (see `review.rs`) gets `needs-review`, and loses it once the record is there.
//! - `sync` also readies follow-ups: an open issue of the owner or the bot with a line
//!   `Start after #<PR> merges` gets `ready` and a comment once each PR it names has merged, and
//!   only once, so the dispatcher can take the label away again. It checks every such issue on each run, so a run that failed or
//!   was skipped is made good by the next one.
//!
//! A push with the workflow's own token starts no CI, so the new head would never get `gate`. The
//! workflow gives `sync` the bot token for its pushes, and sets `KEPLER_PUSH` once it has one.
//! Without it, `sync` still labels conflicts but pushes nothing.

use serde_json::Value;

use crate::{
    Result,
    ratchet::repo,
    review,
    run::output,
    update::{self, Outcome},
};

pub const NEEDS_MERGE: &str = "needs-merge";
pub const NEEDS_FIX: &str = "needs-fix";
pub const NEEDS_REVIEW: &str = "needs-review";
pub const READY: &str = "ready";
/// Labels that mean an issue is taken or waits for a person: those keep what they have.
const BUSY: [&str; 3] = [READY, "in-progress", "blocked"];
/// The login of this repository's bot: the workflow's token posts as it.
const BOT: &str = "github-actions[bot]";

/// Set by the workflow to `true` when it has a token whose pushes start CI.
const PUSH: &str = "KEPLER_PUSH";

/// What `gh` reads of each open PR.
const FIELDS: &str = "number,headRefOid,headRefName,baseRefName,isCrossRepository,labels";

/// Runs `gh` with these arguments and gives what it printed. Tests put a fake in its place.
pub type Gh<'a> = &'a mut dyn FnMut(&[&str]) -> Result<String>;

pub fn gh(args: &[&str]) -> Result<String> {
    output("gh", args)
}

/// An open PR, as `gh pr list --json` with `FIELDS` gives it.
#[derive(Debug, PartialEq)]
pub struct Pr {
    pub number: u64,
    pub head: String,
    /// The name of the head's branch.
    pub branch: String,
    pub base: String,
    pub fork: bool,
    pub labels: Vec<String>,
}

pub fn sync() -> Result {
    let push = std::env::var(PUSH).is_ok_and(|value| value == "true");
    if !push {
        println!("No bot token: clean merges stay unpushed, conflicts are still labeled");
    }
    let mode = update::Mode {
        checks: false,
        push,
    };
    let repo = repo()?;
    let merged = sync_with(
        &repo,
        &mut |pr| update::update(&pr.number.to_string(), mode),
        &mut gh,
    );
    // A PR that failed to sync doesn't hold back the issues waiting on a merge.
    let ready = ready_after_merges(&repo, &mut gh);
    match (merged, ready) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(why), Ok(())) | (Ok(()), Err(why)) => Err(why),
        (Err(one), Err(two)) => Err(format!("{one}\n{two}")),
    }
}

/// Labels `ready` each open issue whose lines `Start after #<PR> merges` name only merged PRs.
/// Only issues of the owner or this repository's bot count: anybody can open one on a public
/// repository, and `ready` lets an agent start on it.
fn ready_after_merges(repo: &str, gh: Gh) -> Result {
    // The REST list, page by page: it has every open issue, and the author's login as GitHub knows
    // it. Pull requests are in it too.
    let lines = gh(&[
        "api",
        "--paginate",
        &format!("repos/{repo}/issues?state=open&per_page=100"),
        "--jq",
        ".[] | select(.pull_request == null) \
         | {number, body, author: .user.login, labels: [.labels[].name]} | @json",
    ])?;
    let mut failed = vec![];
    for line in lines.lines().filter(|line| !line.trim().is_empty()) {
        let issue: Value = serde_json::from_str(line).map_err(|e| format!("an open issue: {e}"))?;
        let number = issue["number"]
            .as_u64()
            .ok_or_else(|| format!("an issue without a number: {issue}"))?;
        let after = start_after(issue["body"].as_str().unwrap_or_default());
        if after.is_empty() {
            continue;
        }
        let author = issue["author"].as_str().unwrap_or_default();
        if !trusted(repo, author) {
            println!("issue #{number}: opened by {author}, so it waits for a person");
            continue;
        }
        let labels = issue["labels"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let busy = labels
            .iter()
            .any(|label| BUSY.iter().any(|busy| label == *busy));
        if busy {
            continue;
        }
        if let Err(why) = ready_after(repo, number, &after, gh) {
            failed.push(format!("#{number}: {why}"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// The repository's owner, or its bot, which posts as the workflow.
fn trusted(repo: &str, login: &str) -> bool {
    let owner = repo.split('/').next().unwrap_or_default();
    !login.is_empty() && (login == owner || login == BOT)
}

fn ready_after(repo: &str, number: u64, after: &[u64], gh: Gh) -> Result {
    let mark = ready_mark();
    // Once readied, never again: the dispatcher takes `ready` away when it starts an agent. A run
    // that stopped between the comment and the label left no `labeled` event after the comment:
    // the label is still owed.
    if let Some(at) = trusted_comment_at(repo, number, &mark, gh)? {
        if labeled_since(repo, number, READY, &at, gh)? {
            return Ok(());
        }
        return add_ready(repo, number, gh);
    }
    for pr in after {
        let state = gh(&[
            "pr",
            "view",
            &pr.to_string(),
            "--repo",
            repo,
            "--json",
            "state",
            "--jq",
            ".state",
        ])?;
        if state.trim() != "MERGED" {
            println!(
                "issue #{number}: waits for #{pr}, which is {}",
                state.trim()
            );
            return Ok(());
        }
    }
    let body = ready_comment(after);
    // The comment first: it says the PRs merged, and the next run adds a label that is missing.
    gh(&[
        "issue",
        "comment",
        &number.to_string(),
        "--repo",
        repo,
        "--body",
        &body,
    ])?;
    add_ready(repo, number, gh)
}

fn add_ready(repo: &str, number: u64, gh: Gh) -> Result {
    gh(&[
        "issue",
        "edit",
        &number.to_string(),
        "--repo",
        repo,
        "--add-label",
        READY,
    ])?;
    println!("issue #{number}: --add-label {READY}");
    Ok(())
}

/// When the owner or the bot first commented on the issue with the first line `mark`. Nobody
/// else's comment counts: it would label an issue whose PRs haven't merged.
fn trusted_comment_at(repo: &str, number: u64, mark: &str, gh: Gh) -> Result<Option<String>> {
    let lines = gh(&[
        "api",
        "--paginate",
        &format!("repos/{repo}/issues/{number}/comments?per_page=100"),
        "--jq",
        ".[] | [.user.login, .created_at, .body] | @json",
    ])?;
    for line in lines.lines().filter(|line| !line.trim().is_empty()) {
        let (login, at, body): (String, String, String) =
            serde_json::from_str(line).map_err(|e| format!("a comment: {e}"))?;
        if body.lines().next() == Some(mark) && trusted(repo, &login) {
            return Ok(Some(at));
        }
    }
    Ok(None)
}

/// Whether `label` was added to the issue at `at` or later. GitHub's times are all UTC in one
/// format, so they sort as text.
fn labeled_since(repo: &str, number: u64, label: &str, at: &str, gh: Gh) -> Result<bool> {
    let lines = gh(&[
        "api",
        "--paginate",
        &format!("repos/{repo}/issues/{number}/events?per_page=100"),
        "--jq",
        ".[] | select(.event == \"labeled\") | [.label.name, .created_at] | @json",
    ])?;
    for line in lines.lines().filter(|line| !line.trim().is_empty()) {
        let (name, when): (String, String) =
            serde_json::from_str(line).map_err(|e| format!("an event: {e}"))?;
        if name == label && when.as_str() >= at {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The PRs of the lines `Start after #<PR> merges`, in order. A `.` may end the line.
fn start_after(body: &str) -> Vec<u64> {
    body.lines()
        .filter_map(|line| {
            let line = line.trim();
            let line = line.strip_suffix('.').unwrap_or(line);
            line.strip_prefix("Start after #")?
                .strip_suffix(" merges")?
                .parse()
                .ok()
        })
        .collect()
}

/// One per issue, whatever PRs it names: an edit of those lines doesn't ready it again.
fn ready_mark() -> String {
    mark(READY, "after-merges")
}

fn ready_comment(after: &[u64]) -> String {
    let prs: Vec<String> = after.iter().map(|pr| format!("#{pr}")).collect();
    format!(
        "{}\n{} merged, so this issue is `{READY}`: an agent may start on it.",
        ready_mark(),
        prs.join(", ")
    )
}

/// `update` merges `main` into one PR. A PR it fails on doesn't stop the others.
fn sync_with(repo: &str, update: &mut dyn FnMut(&Pr) -> Result<Outcome>, gh: Gh) -> Result {
    let mut failed = vec![];
    let all = open(repo, gh)?;
    for pr in all.iter().filter(|pr| pr.base == "main") {
        let number = pr.number;
        if let Err(why) = clear_stale_fix(repo, pr, gh) {
            failed.push(format!("#{number}: {why}"));
        }
        if pr.fork {
            println!("#{number}: comes from a fork, which this can't push to");
            continue;
        }
        let done = match update(pr) {
            Ok(Outcome::Conflict {
                pr: at,
                settled,
                files,
                ..
            }) => {
                // In a stack the conflict can be in a PR below this one: that one gets the label
                // and the files. This one waits for it.
                let at = at.and_then(|at| all.iter().find(|other| other.number == at));
                let at = at.unwrap_or(pr);
                if at.number != number {
                    println!("#{number}: waits for #{}", at.number);
                }
                println!(
                    "#{}: conflicts with main in {}",
                    at.number,
                    files.join(", ")
                );
                clear_merge(repo, &all, &settled, at.number, gh)
                    .and_then(|()| set_label(repo, at, NEEDS_MERGE, true, gh))
                    .and_then(|()| {
                        let body = merge_comment(at.number, &at.head, &files);
                        comment_once(repo, at.number, &body, gh)
                    })
                    // A label of an earlier sync would send a merge fixer to this branch, which
                    // has nothing to settle until the one below does.
                    .and_then(|()| {
                        if at.number == number {
                            Ok(())
                        } else {
                            set_label(repo, pr, NEEDS_MERGE, false, gh)
                        }
                    })
            }
            Ok(Outcome::Current { prs } | Outcome::Merged { prs }) => {
                clear_merge(repo, &all, &prs, number, gh)
                    .and_then(|()| set_label(repo, pr, NEEDS_MERGE, false, gh))
            }
            Err(why) => Err(why),
        };
        if let Err(why) = done {
            failed.push(format!("#{number}: {why}"));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

/// Takes `needs-merge` from the PRs of a stack that merged `main` cleanly, except `skip`. One below
/// may have had it from an earlier conflict, and its own turn never comes when it goes into another
/// PR's branch.
fn clear_merge(repo: &str, all: &[Pr], settled: &[u64], skip: u64, gh: Gh) -> Result {
    all.iter()
        .filter(|other| other.number != skip && settled.contains(&other.number))
        .try_for_each(|at| set_label(repo, at, NEEDS_MERGE, false, gh))
}

/// `run` is the id of a CI run that ended, on the commit `sha`.
pub fn gate(run: &str, sha: &str) -> Result {
    gate_with(&repo()?, run, sha, &mut gh)
}

fn gate_with(repo: &str, run: &str, sha: &str, gh: Gh) -> Result {
    let jobs = gh(&[
        "api",
        "--paginate",
        &format!("repos/{repo}/actions/runs/{run}/jobs?per_page=100"),
        "--jq",
        ".jobs[] | [.name, .conclusion] | @json",
    ])?;
    let verdict = verdict(&jobs)?;
    let prs: Vec<Pr> = open(repo, gh)?
        .into_iter()
        .filter(|pr| pr.head == sha)
        .collect();
    if prs.is_empty() {
        println!("no open PR has the head {sha}: it got a newer one, or it closed");
    }
    let server = std::env::var("GITHUB_SERVER_URL").unwrap_or_else(|_| "https://github.com".into());
    let url = format!("{server}/{repo}/actions/runs/{run}");
    for pr in &prs {
        match &verdict {
            Gate::Passed => set_label(repo, pr, NEEDS_FIX, false, gh)?,
            Gate::Failed(parts) => {
                println!("#{}: gate failed in {}", pr.number, parts.join(", "));
                // The comment first: `clear_stale_fix` takes a label without one for its head.
                comment_once(repo, pr.number, &fix_comment(sha, parts, &url), gh)?;
                set_label(repo, pr, NEEDS_FIX, true, gh)?;
            }
            Gate::Unknown => println!("#{}: the run didn't decide `gate`", pr.number),
        }
    }
    Ok(())
}

/// Checks every open PR, so that each run leaves all labels right, whichever event came first.
pub fn review() -> Result {
    review_with(&repo()?, &mut gh, &mut review::can_write)
}

fn review_with(repo: &str, gh: Gh, can_write: &mut dyn FnMut(&str) -> Result<bool>) -> Result {
    for pr in &open(repo, gh)? {
        let number = pr.number.to_string();
        let view = gh(&[
            "pr",
            "view",
            &number,
            "--repo",
            repo,
            "--json",
            review::FIELDS,
        ])?;
        let view: Value =
            serde_json::from_str(&view).map_err(|e| format!("gh pr view {number}: {e}"))?;
        let missing = match review::record(&view, can_write) {
            Ok(_) => false,
            Err(why) => {
                println!("#{number}: {why}");
                true
            }
        };
        set_label(repo, pr, NEEDS_REVIEW, missing, gh)?;
        clear_stale_fix(repo, pr, gh)?;
    }
    Ok(())
}

/// `needs-fix` speaks of the head its comment names. A newer head would keep it until its own
/// `gate` passes, and a run that is cancelled, or a head that conflicts and gets no CI, never
/// ends one. So it goes as soon as a comment shows that it failed on an older head. Without any
/// such comment, deleted or edited, nothing shows that: the label stays until `gate` passes.
fn clear_stale_fix(repo: &str, pr: &Pr, gh: Gh) -> Result {
    if !pr.labels.iter().any(|label| label == NEEDS_FIX) {
        return Ok(());
    }
    let now = mark(NEEDS_FIX, &pr.head);
    // The mark without its head and ` -->`.
    let any = mark(NEEDS_FIX, "");
    let any = any.trim_end_matches(" -->");
    let marks = first_lines(repo, pr.number, gh)?;
    let marks: Vec<&String> = marks.iter().filter(|line| line.starts_with(any)).collect();
    if marks.iter().any(|line| **line == now) {
        return Ok(());
    }
    if marks.is_empty() {
        println!(
            "#{}: no comment says which head `{NEEDS_FIX}` is for: it stays",
            pr.number
        );
        return Ok(());
    }
    // `pr` was read before the other PRs' turns. A push since then can have failed `gate` already,
    // with a comment that the head read then doesn't know: that label is right.
    if live_head(repo, pr.number, gh)? != pr.head {
        println!(
            "#{}: got a new head since it was read: `{NEEDS_FIX}` stays",
            pr.number
        );
        return Ok(());
    }
    println!("#{}: `{NEEDS_FIX}` was for an older head", pr.number);
    set_label(repo, pr, NEEDS_FIX, false, gh)
}

/// The head the PR has now.
fn live_head(repo: &str, number: u64, gh: Gh) -> Result<String> {
    let number = number.to_string();
    let view = gh(&[
        "pr",
        "view",
        &number,
        "--repo",
        repo,
        "--json",
        "headRefOid",
    ])?;
    let view: Value =
        serde_json::from_str(&view).map_err(|e| format!("gh pr view {number}: {e}"))?;
    view["headRefOid"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| format!("gh pr view {number} gave no head: {view}"))
}

/// What a CI run says about `gate`.
#[derive(Debug, PartialEq)]
enum Gate {
    Passed,
    /// The parts that failed, such as `tests`.
    Failed(Vec<String>),
    /// Cancelled for a newer push, or still without `gate`: nothing to say.
    Unknown,
}

/// From the run's jobs, each a JSON `[name, conclusion]` on its own line. The run's own conclusion
/// doesn't do: the job `live` isn't a part of the gate.
fn verdict(jobs: &str) -> Result<Gate> {
    let mut gate = None;
    let mut failed = vec![];
    for line in jobs.lines().filter(|line| !line.trim().is_empty()) {
        let (name, conclusion): (String, Option<String>) =
            serde_json::from_str(line).map_err(|e| format!("a job: {e}: {line}"))?;
        let conclusion = conclusion.unwrap_or_default();
        if name == "gate" {
            gate = Some(conclusion);
        } else if let Some(part) = name.strip_prefix("part (").and_then(|p| p.strip_suffix(')'))
            // A part that fails cancels the others. Those didn't fail.
            && ["failure", "timed_out"].contains(&conclusion.as_str())
        {
            failed.push(part.to_owned());
        }
    }
    Ok(match gate.as_deref() {
        Some("success") => Gate::Passed,
        // `gate` runs even in a cancelled run, and fails there with no part failed.
        Some("failure") if !failed.is_empty() => Gate::Failed(failed),
        _ => Gate::Unknown,
    })
}

pub fn open(repo: &str, gh: Gh) -> Result<Vec<Pr>> {
    let args = [
        "pr", "list", "--repo", repo, "--state", "open", "--limit", "1000", "--json", FIELDS,
    ];
    list(&gh(&args)?)
}

fn list(json: &str) -> Result<Vec<Pr>> {
    let list: Value = serde_json::from_str(json).map_err(|e| format!("gh pr list: {e}"))?;
    let list = list.as_array().ok_or("gh pr list gave no list")?;
    let text = |pr: &Value, key: &str| {
        pr[key]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("a PR without {key}: {pr}"))
    };
    list.iter()
        .map(|pr| {
            Ok(Pr {
                number: pr["number"]
                    .as_u64()
                    .ok_or_else(|| format!("a PR without a number: {pr}"))?,
                head: text(pr, "headRefOid")?,
                branch: text(pr, "headRefName")?,
                base: text(pr, "baseRefName")?,
                fork: pr["isCrossRepository"] == true,
                labels: pr["labels"]
                    .as_array()
                    .map(Vec::as_slice)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|label| label["name"].as_str().map(str::to_owned))
                    .collect(),
            })
        })
        .collect()
}

/// Adds the label or takes it away, unless the PR has it that way already.
fn set_label(repo: &str, pr: &Pr, label: &str, on: bool, gh: Gh) -> Result {
    if pr.labels.iter().any(|have| have == label) == on {
        return Ok(());
    }
    let flag = if on { "--add-label" } else { "--remove-label" };
    let number = pr.number.to_string();
    gh(&["pr", "edit", &number, "--repo", repo, flag, label])?;
    println!("#{number}: {flag} {label}");
    Ok(())
}

/// Posts `body` unless the PR has it already. Its first line marks it, with the head in it: one
/// comment per head and label.
fn comment_once(repo: &str, number: u64, body: &str, gh: Gh) -> Result {
    let mark = body.lines().next().unwrap_or_default();
    if has_comment(repo, number, mark, gh)? {
        return Ok(());
    }
    let number = number.to_string();
    gh(&["pr", "comment", &number, "--repo", repo, "--body", body]).map(drop)
}

/// Whether a comment on the issue or PR starts with the line `mark`.
pub fn has_comment(repo: &str, number: u64, mark: &str, gh: Gh) -> Result<bool> {
    Ok(first_lines(repo, number, gh)?
        .iter()
        .any(|line| line == mark))
}

/// The first line of each comment on the issue or PR.
fn first_lines(repo: &str, number: u64, gh: Gh) -> Result<Vec<String>> {
    let bodies = gh(&[
        "api",
        "--paginate",
        &format!("repos/{repo}/issues/{number}/comments?per_page=100"),
        "--jq",
        ".[].body | @json",
    ])?;
    bodies
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let old: String = serde_json::from_str(line).map_err(|e| format!("a comment: {e}"))?;
            Ok(old.lines().next().unwrap_or_default().to_owned())
        })
        .collect()
}

/// The first line of the comment that says why `label` is on a PR at `head`: one per head.
pub fn mark(label: &str, head: &str) -> String {
    format!("<!-- kepler-{label} {head} -->")
}

fn merge_comment(number: u64, head: &str, files: &[String]) -> String {
    let files: Vec<String> = files.iter().map(|file| format!("- `{file}`")).collect();
    format!(
        "{}\nThis PR conflicts with `main` at {head}, and \
         `cargo xtask update {number}` can't settle it. Merge these files by hand:\n\n{}\n\n\
         Then push. `{NEEDS_MERGE}` goes once `main` merges in cleanly. The new head needs the \
         status `review` again.",
        mark(NEEDS_MERGE, head),
        files.join("\n")
    )
}

fn fix_comment(sha: &str, parts: &[String], url: &str) -> String {
    let parts: Vec<String> = parts.iter().map(|part| format!("`{part}`")).collect();
    format!(
        "{}\n`gate` failed on {sha}, in {}: {url}\n\nRun a part \
         with `cargo xtask gate --part <part>`. `{NEEDS_FIX}` goes once `gate` passes.",
        mark(NEEDS_FIX, sha),
        parts.join(", ")
    )
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    const WORKFLOW: &str = include_str!("../../.github/workflows/pipeline.yml");

    fn pr(number: u64, labels: &[&str]) -> Value {
        json!({
            "number": number,
            "headRefOid": format!("h{number}"),
            "headRefName": format!("b{number}"),
            "baseRefName": "main",
            "isCrossRepository": false,
            "labels": labels.iter().map(|name| json!({ "name": name })).collect::<Vec<_>>(),
        })
    }

    /// Runs `body` with a fake `gh` that answers each call with the first reply whose start it
    /// matches, or nothing. Gives the result and the calls.
    fn with_gh(
        replies: &[(&str, String)],
        body: impl FnOnce(Gh) -> Result,
    ) -> (Result, Vec<String>) {
        let mut calls = vec![];
        let result = {
            let mut gh = |args: &[&str]| {
                let call = args.join(" ");
                let reply = replies
                    .iter()
                    .find(|(start, _)| call.starts_with(start))
                    .map(|(_, reply)| reply.clone());
                calls.push(call);
                match reply {
                    Some(reply) if reply == "ERR" => Err("gh failed".to_owned()),
                    reply => Ok(reply.unwrap_or_default()),
                }
            };
            body(&mut gh)
        };
        (result, calls)
    }

    fn edits(calls: &[String]) -> Vec<&str> {
        calls
            .iter()
            .filter(|call| call.starts_with("pr edit") || call.starts_with("pr comment"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn reads_the_list() {
        let json = json!([
            pr(1, &["needs-fix", "ready"]),
            {
                "number": 2,
                "headRefOid": "b",
                "headRefName": "c",
                "baseRefName": "x",
                "isCrossRepository": true,
            },
        ]);
        assert_eq!(
            list(&json.to_string()).unwrap(),
            [
                Pr {
                    number: 1,
                    head: "h1".into(),
                    branch: "b1".into(),
                    base: "main".into(),
                    fork: false,
                    labels: vec!["needs-fix".into(), "ready".into()],
                },
                Pr {
                    number: 2,
                    head: "b".into(),
                    branch: "c".into(),
                    base: "x".into(),
                    fork: true,
                    labels: vec![],
                },
            ]
        );
        assert!(list(r#"[{"headRefOid": "a", "baseRefName": "main"}]"#).is_err());
        assert!(list(r#"[{"number": 1, "baseRefName": "main"}]"#).is_err());
        assert!(list(r#"[{"number": 1, "headRefOid": "a"}]"#).is_err());
        assert!(list(r#"[{"number": 1, "headRefOid": "a", "baseRefName": "main"}]"#).is_err());
        assert!(list("{}").is_err());
        assert!(list("not json").is_err());
    }

    #[test]
    fn a_label_changes_only_when_it_must() {
        let pr = list(&json!([pr(4, &[NEEDS_FIX])]).to_string())
            .unwrap()
            .remove(0);
        let (result, calls) = with_gh(&[], |gh| {
            set_label("o/r", &pr, NEEDS_FIX, true, gh)?;
            set_label("o/r", &pr, NEEDS_REVIEW, false, gh)?;
            set_label("o/r", &pr, NEEDS_FIX, false, gh)?;
            set_label("o/r", &pr, NEEDS_REVIEW, true, gh)
        });
        result.unwrap();
        assert_eq!(
            calls,
            [
                "pr edit 4 --repo o/r --remove-label needs-fix",
                "pr edit 4 --repo o/r --add-label needs-review",
            ]
        );
    }

    #[test]
    fn one_comment_per_head() {
        let ours = merge_comment(7, "abc", &["a".into()]);
        let other = merge_comment(7, "abd", &["a".into()]);
        let quoted = format!("LGTM\n{}", ours.lines().next().unwrap());
        let bodies = |list: &[&str]| {
            list.iter()
                .map(|body| serde_json::to_string(body).unwrap() + "\n")
                .collect::<String>()
        };
        for (old, posts) in [
            (bodies(&[&quoted, &ours]), false),
            (bodies(&[&quoted, &other]), true),
            (String::new(), true),
        ] {
            let (result, calls) = with_gh(&[("api", old)], |gh| comment_once("o/r", 7, &ours, gh));
            result.unwrap();
            assert_eq!(
                calls.last().unwrap().starts_with("pr comment 7"),
                posts,
                "{calls:?}"
            );
        }
        // A head that starts like another one is not that one.
        assert!(!merge_comment(7, "ab", &[]).starts_with(ours.lines().next().unwrap()));
        let (result, _) = with_gh(&[("api", "not json".into())], |gh| {
            comment_once("o/r", 7, &ours, gh)
        });
        assert!(result.is_err());
    }

    #[test]
    fn the_comments_name_what_to_do() {
        let text = merge_comment(649, "0123abc", &["page".into(), "Cargo.toml".into()]);
        assert!(
            text.starts_with("<!-- kepler-needs-merge 0123abc -->\n"),
            "{text}"
        );
        assert!(text.contains("\n- `page`\n- `Cargo.toml`\n"), "{text}");
        assert!(text.contains("`cargo xtask update 649`"), "{text}");
        let text = fix_comment(
            "0123abc",
            &["tests".into(), "fuzz".into()],
            "https://x/runs/9",
        );
        assert!(
            text.starts_with("<!-- kepler-needs-fix 0123abc -->\n"),
            "{text}"
        );
        assert!(
            text.contains("in `tests`, `fuzz`: https://x/runs/9"),
            "{text}"
        );
    }

    #[test]
    fn sync_labels_conflicts_and_clears_the_rest() {
        let prs = json!([
            pr(1, &[]),
            pr(2, &[NEEDS_MERGE]),
            pr(3, &[NEEDS_MERGE]),
            {
                "number": 4,
                "headRefOid": "h4",
                "headRefName": "b4",
                "baseRefName": "b1",
                "isCrossRepository": false,
            },
            {
                "number": 5,
                "headRefOid": "h5",
                "headRefName": "b5",
                "baseRefName": "main",
                "isCrossRepository": true,
            },
            pr(6, &[]),
            pr(7, &[]),
        ]);
        let mut updated = vec![];
        let (result, calls) = with_gh(&[("pr list", prs.to_string())], |gh| {
            sync_with(
                "o/r",
                &mut |pr| {
                    updated.push(pr.number);
                    match pr.number {
                        1 | 3 => Ok(Outcome::Conflict {
                            pr: Some(pr.number),
                            settled: vec![],
                            why: "stop".into(),
                            files: vec!["page".into()],
                        }),
                        2 => Ok(Outcome::Merged { prs: vec![2] }),
                        6 => Err("can't fetch".into()),
                        _ => Ok(Outcome::Current {
                            prs: vec![pr.number],
                        }),
                    }
                },
                gh,
            )
        });
        // One PR that failed fails the run, after the others.
        assert_eq!(result.unwrap_err(), "#6: can't fetch");
        // Not the PR into another branch: `update` of the PR into `main` takes its stack along.
        // Not a fork's: its branch isn't ours to push.
        assert_eq!(updated, [1, 2, 3, 6, 7]);
        let edits = edits(&calls);
        assert_eq!(edits.len(), 4, "{edits:?}");
        assert_eq!(edits[0], "pr edit 1 --repo o/r --add-label needs-merge");
        assert!(
            edits[1].starts_with("pr comment 1 --repo o/r --body <!-- kepler-needs-merge h1 -->")
        );
        assert!(edits[1].contains("- `page`"));
        assert_eq!(edits[2], "pr edit 2 --repo o/r --remove-label needs-merge");
        assert!(edits[3].starts_with("pr comment 3 --repo o/r --body"));
    }

    #[test]
    fn sync_goes_on_after_a_label_that_fails() {
        let prs = json!([pr(1, &[]), pr(2, &[])]).to_string();
        let mut updated = vec![];
        let (result, _) = with_gh(&[("pr list", prs), ("pr edit 1", "ERR".into())], |gh| {
            sync_with(
                "o/r",
                &mut |pr| {
                    updated.push(pr.number);
                    Ok(Outcome::Conflict {
                        pr: Some(pr.number),
                        settled: vec![],
                        why: String::new(),
                        files: vec![],
                    })
                },
                gh,
            )
        });
        assert_eq!(result.unwrap_err(), "#1: gh failed");
        assert_eq!(updated, [1, 2]);
    }

    #[test]
    fn reads_the_lines_start_after() {
        let body = "Fix it.\n\nStart after #12 merges\n  Start after #13 merges.\n\
                    start after #14 merges\nStart after #x merges\nStart after #15\n\
                    Do not Start after #16 merges";
        assert_eq!(start_after(body), [12, 13]);
        assert!(start_after("").is_empty());
        let text = ready_comment(&[12, 13]);
        assert!(
            text.starts_with("<!-- kepler-ready after-merges -->\n#12, #13 merged"),
            "{text}"
        );
        // One mark per issue: other PRs, or the same in another order, don't ready it again.
        assert_eq!(
            ready_comment(&[12, 13]).lines().next(),
            ready_comment(&[13, 12]).lines().next()
        );
        assert_eq!(
            ready_comment(&[1]).lines().next(),
            ready_comment(&[12]).lines().next()
        );
    }

    const ISSUES: &str = "api --paginate repos/o/r/issues?state=open&per_page=100";

    /// An open issue as the REST list gives it, one line each.
    fn issue(number: u64, author: &str, body: &str, labels: &[&str]) -> String {
        json!({ "number": number, "body": body, "author": author, "labels": labels }).to_string()
    }

    fn comment(login: &str, at: &str, body: &str) -> String {
        json!([login, at, body]).to_string()
    }

    fn writes(calls: &[String]) -> Vec<&str> {
        calls
            .iter()
            .filter(|call| call.starts_with("issue comment") || call.starts_with("issue edit"))
            .map(String::as_str)
            .collect()
    }

    #[test]
    fn an_issue_gets_ready_once_its_prs_merge() {
        let issues = [
            issue(1, "jbltx", "Start after #10 merges", &[]),
            issue(
                2,
                "o",
                "Start after #10 merges\nStart after #11 merges",
                &[],
            ),
            issue(3, "o", "Start after #10 merges", &[READY]),
            issue(4, "o", "Start after #10 merges", &["in-progress"]),
            issue(5, "o", "Start after #10 merges", &["blocked"]),
            issue(6, "o", "No line here", &[]),
            // Readied before: the dispatcher took the label, so it stays away.
            issue(7, "o", "Start after #10 merges", &[]),
            issue(8, "o", "Start after #12 merges", &[]),
            json!({ "number": 9, "body": null }).to_string(),
            issue(13, BOT, "Start after #10 merges", &[]),
        ]
        .join("\n");
        let done = comment(BOT, "2026-12-01T10:00:00Z", &ready_comment(&[10]));
        let (result, calls) = with_gh(
            &[
                (ISSUES, issues),
                ("api --paginate repos/o/r/issues/7/comments", done),
                (
                    "api --paginate repos/o/r/issues/7/events",
                    json!(["ready", "2026-12-01T10:00:01Z"]).to_string(),
                ),
                ("pr view 10", "MERGED\n".into()),
                ("pr view 11", "OPEN\n".into()),
                ("pr view 12", "ERR".into()),
            ],
            |gh| ready_after_merges("o/r", gh),
        );
        // One issue that failed fails the run, after the others.
        assert_eq!(result.unwrap_err(), "#8: gh failed");
        let writes = writes(&calls);
        assert_eq!(writes.len(), 2, "{writes:?}");
        assert!(
            writes[0].starts_with(
                "issue comment 13 --repo o/r --body <!-- kepler-ready after-merges -->"
            ),
            "{writes:?}"
        );
        assert_eq!(writes[1], "issue edit 13 --repo o/r --add-label ready");
        // Busy issues, those without the line and those of others ask nothing more.
        for number in [1, 3, 4, 5, 6, 9] {
            assert!(
                !calls
                    .iter()
                    .any(|call| call.contains(&format!("issues/{number}/"))),
                "{calls:?}"
            );
        }
        assert!(ready_after_merges("o/r", &mut |_| Ok("[]".into())).is_err());
        assert!(ready_after_merges("o/r", &mut |_| Ok("{}".into())).is_err());
        assert!(ready_after_merges("o/r", &mut |_| Ok(String::new())).is_ok());
    }

    #[test]
    fn only_the_owner_and_the_bot_ready_an_issue() {
        assert!(trusted("o/r", "o"));
        assert!(trusted("o/r", "github-actions[bot]"));
        for login in ["", "ana-b", "r", "o/r", "app/github-actions"] {
            assert!(!trusted("o/r", login), "{login}");
        }
        let issues = [
            issue(1, "ana-b", "Start after #10 merges", &[]),
            issue(2, "", "Start after #10 merges", &[]),
        ]
        .join("\n");
        let (result, calls) = with_gh(
            &[(ISSUES, issues), ("pr view 10", "MERGED\n".into())],
            |gh| ready_after_merges("o/r", gh),
        );
        result.unwrap();
        // Only the list: no comment, PR or label was asked for.
        assert_eq!(calls.len(), 1, "{calls:?}");
        assert!(calls[0].starts_with(ISSUES), "{calls:?}");
    }

    #[test]
    fn a_label_that_failed_after_its_comment_comes_on_the_next_run() {
        let issues = issue(1, "o", "Start after #10 merges", &[]);
        let ours = comment(BOT, "2026-12-01T10:00:00Z", &ready_comment(&[10]));
        let run = |comments: &str, events: &str| {
            with_gh(
                &[
                    (ISSUES, issues.clone()),
                    (
                        "api --paginate repos/o/r/issues/1/comments",
                        comments.into(),
                    ),
                    ("api --paginate repos/o/r/issues/1/events", events.into()),
                    ("pr view 10", "OPEN\n".into()),
                ],
                |gh| ready_after_merges("o/r", gh),
            )
        };
        // The comment is there, the label never came: add it, without a second comment, and
        // without asking the PRs again.
        let older = json!(["ready", "2026-11-01T00:00:00Z"]).to_string();
        let (result, calls) = run(&ours, &older);
        result.unwrap();
        assert_eq!(
            writes(&calls),
            ["issue edit 1 --repo o/r --add-label ready"]
        );
        assert!(!calls.iter().any(|call| call.starts_with("pr view")));
        // The label came, and went to the dispatcher: nothing more.
        let later = [older, json!(["ready", "2026-12-01T10:00:00Z"]).to_string()].join("\n");
        let (result, calls) = run(&ours, &later);
        result.unwrap();
        assert!(writes(&calls).is_empty(), "{calls:?}");
        // Somebody else's copy of the mark counts for nothing: the PR is still open.
        let theirs = comment("ana-b", "2026-12-01T10:00:00Z", &ready_comment(&[10]));
        let (result, calls) = run(&theirs, "");
        result.unwrap();
        assert!(writes(&calls).is_empty(), "{calls:?}");
        assert!(calls.iter().any(|call| call.starts_with("pr view 10")));
    }

    const JOBS: &str = "api --paginate repos/o/r/actions/runs/";

    fn jobs(list: &[(&str, Option<&str>)]) -> String {
        list.iter()
            .map(|(name, conclusion)| json!([name, conclusion]).to_string() + "\n")
            .collect()
    }

    #[test]
    fn reads_the_gate_from_the_jobs() {
        let red = jobs(&[
            ("part (checks)", Some("success")),
            ("part (tests)", Some("failure")),
            ("part (fuzz)", Some("cancelled")),
            ("part (benches)", Some("timed_out")),
            ("gate", Some("failure")),
            ("live", Some("success")),
        ]);
        assert_eq!(
            verdict(&red).unwrap(),
            Gate::Failed(vec!["tests".into(), "benches".into()])
        );
        // `live` isn't a part of the gate.
        let green = jobs(&[
            ("part (checks)", Some("success")),
            ("gate", Some("success")),
            ("live", Some("failure")),
        ]);
        assert_eq!(verdict(&green).unwrap(), Gate::Passed);
        // A newer push cancelled the run.
        let cancelled = jobs(&[
            ("part (tests)", Some("cancelled")),
            ("gate", Some("failure")),
        ]);
        assert_eq!(verdict(&cancelled).unwrap(), Gate::Unknown);
        let unfinished = jobs(&[("part (tests)", Some("failure")), ("gate", None)]);
        assert_eq!(verdict(&unfinished).unwrap(), Gate::Unknown);
        assert_eq!(verdict("").unwrap(), Gate::Unknown);
        assert!(verdict("{}").is_err());
    }

    #[test]
    fn gate_labels_the_prs_with_this_head() {
        let prs = json!([pr(1, &[]), pr(2, &[]), pr(3, &[NEEDS_FIX])]).to_string();
        let red = jobs(&[("part (tests)", Some("failure")), ("gate", Some("failure"))]);
        let (result, calls) = with_gh(&[("pr list", prs.clone()), (JOBS, red)], |gh| {
            gate_with("o/r", "9", "h1", gh)
        });
        result.unwrap();
        assert!(calls[0].starts_with("api --paginate repos/o/r/actions/runs/9/jobs"));
        let red_edits = edits(&calls);
        assert_eq!(red_edits.len(), 2, "{red_edits:?}");
        // The comment comes first, so that a label never lacks the comment for its head.
        assert!(
            red_edits[0].starts_with("pr comment 1 --repo o/r --body <!-- kepler-needs-fix h1 -->")
        );
        assert!(
            red_edits[0].contains("/o/r/actions/runs/9"),
            "{}",
            red_edits[0]
        );
        assert_eq!(red_edits[1], "pr edit 1 --repo o/r --add-label needs-fix");

        let green = jobs(&[("gate", Some("success"))]);
        let (result, calls) = with_gh(&[("pr list", prs.clone()), (JOBS, green)], |gh| {
            gate_with("o/r", "9", "h3", gh)
        });
        result.unwrap();
        assert_eq!(
            edits(&calls),
            ["pr edit 3 --repo o/r --remove-label needs-fix"]
        );

        // An old head, or a run that decided nothing: no label changes.
        for (sha, jobs) in [
            (
                "old",
                jobs(&[("gate", Some("failure")), ("part (x)", Some("failure"))]),
            ),
            ("h3", String::new()),
        ] {
            let (result, calls) = with_gh(&[("pr list", prs.clone()), (JOBS, jobs)], |gh| {
                gate_with("o/r", "9", sha, gh)
            });
            result.unwrap();
            assert_eq!(edits(&calls), Vec::<&str>::new());
        }
    }

    #[test]
    fn review_labels_the_prs_without_a_record() {
        let prs = json!([pr(1, &[]), pr(2, &[NEEDS_REVIEW]), pr(3, &[NEEDS_REVIEW])]).to_string();
        let view = |comment: &str| {
            json!({
                "number": 1,
                "title": "ci: x",
                "body": "",
                "author": { "login": "worker", "is_bot": false },
                "comments": [{
                    "body": comment,
                    "author": { "login": "jbltx" },
                    "authorAssociation": "OWNER",
                }],
                "files": [{ "path": "xtask/src/main.rs", "additions": 1, "deletions": 0 }],
            })
            .to_string()
        };
        let record = "Review (gpt-6.3-astra, low): P0 0, P1 0, P2 0, P3 0";
        let (result, calls) = with_gh(
            &[
                ("pr list", prs),
                ("pr view 1", view("LGTM")),
                ("pr view 2", view(record)),
                ("pr view 3", view("nothing")),
            ],
            |gh| review_with("o/r", gh, &mut |_| Ok(true)),
        );
        result.unwrap();
        assert!(calls.contains(&format!("pr view 1 --repo o/r --json {}", review::FIELDS)));
        assert_eq!(
            edits(&calls),
            [
                "pr edit 1 --repo o/r --add-label needs-review",
                "pr edit 2 --repo o/r --remove-label needs-review",
            ]
        );
        let (result, _) = with_gh(
            &[
                ("pr list", json!([pr(1, &[])]).to_string()),
                ("pr view", "x".into()),
            ],
            |gh| review_with("o/r", gh, &mut |_| Ok(true)),
        );
        assert!(result.is_err());
    }

    #[test]
    fn sync_labels_the_pr_below_that_conflicts() {
        // #2 depends on #1, whose branch conflicts. #1 is in a stack too, into #3's branch, so
        // that its own turn never comes. #2 has `needs-merge` from an earlier sync, when its own
        // branch conflicted.
        let prs = json!([
            {
                "number": 1,
                "headRefOid": "h1",
                "headRefName": "b1",
                "baseRefName": "b3",
                "isCrossRepository": false,
            },
            pr(2, &[NEEDS_MERGE]),
            pr(4, &[]),
        ]);
        let (result, calls) = with_gh(&[("pr list", prs.to_string())], |gh| {
            sync_with(
                "o/r",
                &mut |pr| match pr.number {
                    2 => Ok(Outcome::Conflict {
                        pr: Some(1),
                        settled: vec![],
                        why: "stop".into(),
                        files: vec!["page".into()],
                    }),
                    // A PR that `gh` didn't list: the one asked about takes it.
                    _ => Ok(Outcome::Conflict {
                        pr: Some(99),
                        settled: vec![],
                        why: "stop".into(),
                        files: vec!["lib".into()],
                    }),
                },
                gh,
            )
        });
        result.unwrap();
        let edits = edits(&calls);
        assert_eq!(edits.len(), 5, "{edits:?}");
        assert_eq!(edits[0], "pr edit 1 --repo o/r --add-label needs-merge");
        assert!(
            edits[1].starts_with("pr comment 1 --repo o/r --body <!-- kepler-needs-merge h1 -->"),
            "{}",
            edits[1]
        );
        assert!(edits[1].contains("`cargo xtask update 1`"), "{}", edits[1]);
        assert!(edits[1].contains("- `page`"), "{}", edits[1]);
        // Only #1 has something to settle: a merge fixer on #2 would have nothing to do.
        assert_eq!(edits[2], "pr edit 2 --repo o/r --remove-label needs-merge");
        assert_eq!(edits[3], "pr edit 4 --repo o/r --add-label needs-merge");
        assert!(edits[4].contains("- `lib`"), "{}", edits[4]);
    }

    #[test]
    fn sync_clears_needs_merge_below_once_the_stack_merges() {
        // #2 depends on #1, whose conflict is settled now. #1 goes into #3's branch, so that its
        // own turn never comes.
        let prs = json!([
            {
                "number": 1,
                "headRefOid": "h1",
                "headRefName": "b1",
                "baseRefName": "b3",
                "isCrossRepository": false,
                "labels": [{ "name": NEEDS_MERGE }],
            },
            pr(2, &[]),
            pr(4, &[NEEDS_MERGE]),
        ]);
        let (result, calls) = with_gh(&[("pr list", prs.to_string())], |gh| {
            sync_with(
                "o/r",
                &mut |pr| match pr.number {
                    2 => Ok(Outcome::Merged { prs: vec![1, 2] }),
                    _ => Ok(Outcome::Current { prs: vec![4] }),
                },
                gh,
            )
        });
        result.unwrap();
        // Each label goes once, also from the PR that `sync` asked about.
        assert_eq!(
            edits(&calls),
            [
                "pr edit 1 --repo o/r --remove-label needs-merge",
                "pr edit 4 --repo o/r --remove-label needs-merge",
            ]
        );
    }

    #[test]
    fn sync_clears_needs_merge_below_a_later_conflict() {
        // A stack #3 on #2 on #1. #1 and #2 had conflicts, settled now. #3 conflicts. #1 and #2
        // go into other PRs' branches, so that their own turns never come.
        let into = |number: u64, base: &str| {
            json!({
                "number": number,
                "headRefOid": format!("h{number}"),
                "headRefName": format!("b{number}"),
                "baseRefName": base,
                "isCrossRepository": false,
                "labels": [{ "name": NEEDS_MERGE }],
            })
        };
        let prs = json!([
            into(1, "b9"),
            into(2, "b1"),
            pr(3, &[]),
            pr(4, &[NEEDS_MERGE])
        ]);
        let (result, calls) = with_gh(&[("pr list", prs.to_string())], |gh| {
            sync_with(
                "o/r",
                &mut |pr| {
                    Ok(Outcome::Conflict {
                        pr: Some(pr.number),
                        // #4 conflicts on its own, and #9 isn't listed.
                        settled: if pr.number == 3 { vec![1, 2] } else { vec![9] },
                        why: "stop".into(),
                        files: vec!["page".into()],
                    })
                },
                gh,
            )
        });
        result.unwrap();
        let edits = edits(&calls);
        assert_eq!(edits.len(), 5, "{edits:?}");
        assert_eq!(edits[0], "pr edit 1 --repo o/r --remove-label needs-merge");
        assert_eq!(edits[1], "pr edit 2 --repo o/r --remove-label needs-merge");
        assert_eq!(edits[2], "pr edit 3 --repo o/r --add-label needs-merge");
        assert!(edits[3].starts_with("pr comment 3 --repo o/r --body"));
        assert!(edits[4].starts_with("pr comment 4 --repo o/r --body"));
    }

    #[test]
    fn a_new_head_loses_the_old_needs_fix() {
        let prs = json!([
            pr(1, &[NEEDS_FIX]),
            pr(2, &[NEEDS_FIX]),
            pr(3, &[]),
            pr(4, &[NEEDS_FIX]),
            pr(5, &[NEEDS_FIX]),
        ])
        .to_string();
        let comments = |pr: u64, bodies: &[&str]| {
            (
                format!("api --paginate repos/o/r/issues/{pr}/comments"),
                bodies
                    .iter()
                    .map(|body| serde_json::to_string(body).unwrap() + "\n")
                    .collect::<String>(),
            )
        };
        let failed = |head: &str| fix_comment(head, &["tests".into()], "u");
        // #1 failed on an older head, #2 on the one it has and an older one. The comment of #4 is
        // gone, or its mark was edited: nothing shows that its failure is old.
        let (old, now) = (
            comments(1, &[&failed("h0")]),
            comments(2, &[&failed("h0"), &failed("h2")]),
        );
        let edited = failed("h4").replacen("<!--", "<!- ", 1);
        let gone = comments(4, &["LGTM", &edited]);
        // #5 got a new head after the list was read, and `gate` failed on it already: the
        // comment names a head that the list doesn't know, but the label is right.
        let moved = comments(5, &[&failed("h0"), &failed("h5b")]);
        let head = |head: &str| json!({ "headRefOid": head }).to_string();
        let replies = [
            ("pr list", prs),
            (old.0.as_str(), old.1),
            (now.0.as_str(), now.1),
            (gone.0.as_str(), gone.1),
            (moved.0.as_str(), moved.1),
            ("pr view 1 --repo o/r --json headRefOid", head("h1")),
            ("pr view 5 --repo o/r --json headRefOid", head("h5b")),
            ("pr view", json!({}).to_string()),
        ];
        let wanted = ["pr edit 1 --repo o/r --remove-label needs-fix"];

        // `sync`, after `main` moved, also for a PR that it can't merge.
        let (result, calls) = with_gh(&replies, |gh| {
            sync_with("o/r", &mut |_| Err("can't fetch".into()), gh)
        });
        assert!(result.is_err());
        assert_eq!(edits(&calls), wanted);

        // `review`, when CI starts on a new head.
        let (result, calls) = with_gh(&replies, |gh| review_with("o/r", gh, &mut |_| Ok(true)));
        result.unwrap();
        let fix: Vec<&str> = edits(&calls)
            .into_iter()
            .filter(|edit| edit.contains(NEEDS_FIX))
            .collect();
        assert_eq!(fix, wanted);

        // No label, no question: the comments of a PR without one aren't read.
        assert!(
            !calls.iter().any(|call| call.contains("issues/3/")),
            "{calls:?}"
        );

        // A head that `gh` can't read keeps the label, and says why.
        let replies = [
            ("pr list", json!([pr(1, &[NEEDS_FIX])]).to_string()),
            (old.0.as_str(), comments(1, &[&failed("h0")]).1),
            ("pr view", json!({}).to_string()),
        ];
        let (result, calls) = with_gh(&replies, |gh| clear_stale_fix_all(gh));
        assert!(result.unwrap_err().contains("gave no head"));
        assert_eq!(edits(&calls), Vec::<&str>::new());
    }

    fn clear_stale_fix_all(gh: Gh) -> Result {
        open("o/r", gh)?
            .iter()
            .try_for_each(|pr| clear_stale_fix("o/r", pr, gh))
    }

    /// Each job with the trigger it needs, and no schedule: GitHub delays and skips those.
    #[test]
    fn the_workflow_runs_on_events() {
        assert!(!WORKFLOW.contains("schedule:"), "{WORKFLOW}");
        assert!(!WORKFLOW.contains("pull_request_target"), "{WORKFLOW}");
        for line in [
            "  push:\n    branches: [main]\n",
            "  workflow_run:\n    workflows: [CI]\n    types: [requested, completed]\n",
            "  issue_comment:\n",
            "- run: cargo xtask pipeline sync\n",
            "- run: cargo xtask pipeline gate \"$RUN\" \"$SHA\"\n",
            "- run: cargo xtask pipeline review\n",
            // Pushes with the workflow's own token start no CI.
            "token: ${{ steps.steward.outputs.token || github.token }}",
            "KEPLER_PUSH: ${{ secrets.CREW_STEWARD_KEY != '' }}",
            // Two syncs at once could both comment on one head.
            "group: pipeline-sync\n      cancel-in-progress: false\n",
            "group: pipeline-review\n      cancel-in-progress: true\n",
        ] {
            assert!(WORKFLOW.contains(line), "{line}");
        }
        assert!(WORKFLOW.contains(&format!("{PUSH}: ${{{{ secrets.")));
        // A comment that isn't a review record changes no label.
        assert!(WORKFLOW.contains("startsWith(github.event.comment.body, 'Review (')"));
    }
}
