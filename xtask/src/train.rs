//! The merge train. It merges PRs into `main` that are green and reviewed, tested together.
//!
//! It runs as three jobs, because what ran code from PRs can't be trusted afterwards:
//! 1. `pick` runs no code from a PR. It chooses the PRs and merges them on top of `main`.
//! 2. `test` runs the gates on that commit, with a token that can only read. Only three things
//!    leave it: whether it passed, which PR it blames if not, and the numbers of the gates with a
//!    baseline. `land` only uses those to make baselines stricter, see `tighten`.
//! 3. `land` can write but runs no code from a PR. It merges the commit that `pick` chose, through
//!    a PR of its own. If it can't, because a PR broke the gates or something changed since, it starts the next train.
//!
//! `test` can't change what lands: the commit's hash goes from `pick` to `land` as a job output,
//! and git checks the content against the hash. What stays possible is that a PR makes its own
//! tests pass, or blames another PR. Reviews are there for the first, and the second costs a retry.
//!
//! `test` doesn't run if CI has just tested the same files, which is common for a batch of one PR
//! while `main` stays the same. `pick` finds that out, see `Repo::tested`.
//!
//! All use `main`'s copy of this program, so a PR can't change the rules that judge it.
//!
//! A PR is ready when its last commit has
//! - a successful check `gate`, from CI, and
//! - a successful commit status `review`, which the coordinator sets after a clean review.
//!
//! The PR also needs a record of that review, or a reason why there was none: see `review`.
//!
//! Its title and its change file must follow the rules in `changes`.
//!
//! The train leaves a commit status `train` on the PRs that it refuses, with the reason.
//!
//! `main` only takes squashed commits. So a batch becomes one commit, and GitHub doesn't see that
//! the PRs in it merged. The train closes them, and their status `train` names the commit.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::{
    Result, baselines, changes,
    review::{self, Record},
    run::{command, output, show_command},
};

const LABEL: &str = "gate-change";
/// The status of a PR that broke a batch. The train leaves it out from then on.
const BREAKS: &str =
    "the gates fail with it in the train. Push a fix, or set `review` again to retry";
/// The status of a PR that has the status `review`, but nothing that shows a review.
const NO_RECORD: &str = "no comment `Review round ...` with [P0] to [P3] or `No findings`, and no `No review: <reason>`. Add one and set `review` again";
/// The app that runs GitHub Actions. Another app or person can't fake a check of it.
const ACTIONS: u64 = 15368;
/// In the status of a PR that is on `main`, after the PR's number. The commit comes next.
const LANDED: &str = " merged as ";
/// The workflow whose check `gate` counts as a test of the train.
const CI: &str = ".github/workflows/ci.yml";
/// The title of the note that the job `gate` in it leaves.
const TESTED: &str = "tested";
/// The branches where the train makes baselines stricter.
const BASELINES: &str = "baselines/";
/// Who the train acts as on GitHub.
const BOT: &str = "github-actions[bot]";

/// Changes here can weaken the gates, so they need the owner's label.
pub fn is_protected(path: &str) -> bool {
    let folders = ["gates/", ".github/", "xtask/", ".cargo/"];
    let files = [
        "crates/sim/clippy.toml",
        "rust-toolchain",
        "rust-toolchain.toml",
    ];
    folders.iter().any(|f| path.starts_with(f))
        || files.contains(&path)
        || path.split('/').any(|part| part == "golden")
        || path.ends_with("clippy.toml")
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Pr {
    number: u64,
    title: String,
    head: String,
    /// PRs that must merge first: `Depends on #12` in the description.
    needs: Vec<u64>,
    /// Issues to close: those GitHub links, such as with `Closes #12` in the description.
    closes: Vec<u64>,
    /// Nobody reviewed it, and its description says why. `Workshop::add` checks if that's fine.
    unreviewed: bool,
    /// It changes the gates in `xtask/`, and the owner's label allows that.
    own_gates: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Verdict {
    Ready,
    /// Nothing is wrong. It isn't its turn.
    Wait(String),
    Refuse(String),
}

/// What GitHub knows about a PR.
#[derive(Clone, Debug, Default)]
struct Facts {
    draft: bool,
    fork: bool,
    /// The conclusion of the check `gate` on the last commit, if it finished.
    gate: Option<String>,
    reviewed: bool,
    /// Whether a comment holds the review. Only read if `reviewed`.
    record: Record,
    /// It broke a batch, and nobody set `review` since.
    broke: bool,
    /// A train merged this very commit as that one on `main`, but the PR is still open.
    landed: Option<String>,
    /// When the owner added the label, if the PR has it.
    label_added: Option<String>,
    /// When the last commit was pushed to the branch, if the PR has the label.
    pushed: Option<String>,
    files: Vec<String>,
    title: String,
}

fn judge(facts: &Facts) -> Verdict {
    if facts.fork {
        return Verdict::Refuse("it comes from a fork".into());
    }
    if facts.landed.is_some() {
        return Verdict::Wait("it's on `main` already, `land` closes it".into());
    }
    if facts.draft {
        return Verdict::Wait("it's a draft".into());
    }
    // `files` holds the changes of the PRs below it too. So `Workshop::add` looks for a change file.
    if let Err(why) = changes::is_noticed(&facts.title) {
        return Verdict::Refuse(why);
    }
    if let Some(file) = facts.files.iter().find(|f| is_protected(f)) {
        let Some(added) = &facts.label_added else {
            return Verdict::Refuse(format!("{file} needs the owner's label `{LABEL}`"));
        };
        let Some(pushed) = &facts.pushed else {
            return Verdict::Wait("GitHub doesn't say when its last commit was pushed".into());
        };
        // Times from GitHub are ISO 8601 in UTC, so text order is time order. In the same second
        // we can't tell what came first.
        if added <= pushed {
            return Verdict::Refuse(format!(
                "new commits after the label `{LABEL}`: add it again"
            ));
        }
    }
    if facts
        .files
        .iter()
        .any(|f| f.starts_with(".github/workflows/"))
    {
        return Verdict::Refuse("GitHub lets only a person merge a workflow change".into());
    }
    match facts.gate.as_deref() {
        None => Verdict::Wait("the check `gate` hasn't finished".into()),
        Some("success") if facts.broke => Verdict::Wait("it broke a batch".into()),
        // Before the status, the review may still be on its way.
        Some("success") if facts.reviewed && facts.record == Record::Missing => {
            Verdict::Refuse(NO_RECORD.into())
        }
        Some("success") if facts.reviewed => Verdict::Ready,
        Some("success") => Verdict::Wait("it has no clean review".into()),
        Some(_) => Verdict::Refuse("the check `gate` failed".into()),
    }
}

/// Whether a PR changes the gates with the owner's label. Its batch then runs its gates, not those of
/// `main`: a new rule and what it needs come together. `judge` says whether the label still counts,
/// so ask only for a PR that is ready.
fn has_own_gates(facts: &Facts) -> bool {
    facts.label_added.is_some() && facts.files.iter().any(|file| file.starts_with("xtask/"))
}

/// Why a PR that `pick` refused is still refused. `refused` is what `pick` wrote down, `now` is what
/// GitHub knows since, and `None` if the PR isn't open. Minutes have passed, and somebody can have
/// added the label, a review or a commit.
fn still_refused(refused: &Value, now: Option<&(Pr, Facts)>, main_moved: bool) -> Option<String> {
    let (pr, facts) = now?;
    // The next train looks at a new commit.
    if refused["head"] != pr.head.as_str() {
        return None;
    }
    match judge(facts) {
        Verdict::Refuse(why) => Some(why),
        Verdict::Wait(_) => None,
        // It was ready before, and `pick` refused it for what it saw when it merged the PR into the
        // batch. That depends on `main`, the title and the description.
        Verdict::Ready => {
            let same = refused["is_ready"] == true
                && !main_moved
                && refused["title"] == pr.title.as_str()
                && refused["unreviewed"] == pr.unreviewed;
            same.then(|| text(&refused["why"]))
        }
    }
}

/// The accounts that set the status `review` of a commit. Only who can write to the repository can.
fn reviewers(statuses: &Value) -> Vec<&str> {
    list(&statuses["statuses"])
        .iter()
        .filter(|status| status["context"] == "review")
        .filter_map(|status| status["creator"]["login"].as_str())
        // A workflow isn't a reviewer.
        .filter(|who| *who != BOT)
        .collect()
}

/// Finds `Depends on #12` and `Depends on https://github.com/a/b/pull/12`. Reads only the first
/// sentence, so `Depends on #12. Part of #3.` needs #12 alone.
pub fn needs(body: &str) -> Vec<u64> {
    let mut found = vec![];
    for line in body.lines() {
        let line = line.trim_start_matches(['-', '*', ' ']).to_lowercase();
        let Some(rest) = line.strip_prefix("depends on") else {
            continue;
        };
        let rest = first_sentence(rest);
        for (at, mark) in rest.match_indices("/pull/").chain(rest.match_indices('#')) {
            let digits: String = rest[at + mark.len()..]
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            found.extend(digits.parse::<u64>().ok());
        }
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Words that start another sentence in the same line, such as `Depends on #12, part of #3`.
const NEXT_SENTENCE: [&str; 8] = [
    "part of", "closes", "fixes", "resolves", "see ", "refs ", "related", "follow",
];

/// The text up to the end of its first sentence: a `.`, `;`, `!` or `?` before a space or the end
/// of the line, or a word in `NEXT_SENTENCE` that starts a word. A `.` in a URL doesn't end it,
/// and neither does a word inside a URL, such as `bugfixes` or `/fixes/`.
fn first_sentence(text: &str) -> &str {
    let mut end = text.len();
    for (at, c) in text.char_indices() {
        let next = text[at + c.len_utf8()..].chars().next();
        if matches!(c, '.' | ';' | '!' | '?') && next.is_none_or(char::is_whitespace) {
            end = at;
            break;
        }
    }
    for word in NEXT_SENTENCE {
        let starts_word = |&(at, _): &(usize, &str)| {
            text[..at]
                .chars()
                .next_back()
                .is_none_or(|c| c.is_whitespace() || matches!(c, ',' | '('))
        };
        if let Some((at, _)) = text[..end].match_indices(word).find(starts_word) {
            end = at;
        }
    }
    &text[..end]
}

/// Why a PR that needs a PR not on `main` waits. A number that is an issue never lands, so that
/// one says so: whoever wrote it can correct it.
fn blocked_why(pr: &Pr, issues: &[u64]) -> String {
    match pr.needs.iter().find(|n| issues.contains(n)) {
        Some(n) => format!("#{n} is an issue, not a PR"),
        None => "it needs another PR first".to_owned(),
    }
}

/// The issues of this repository that GitHub would close if the PR merged by itself. GitHub
/// reads the keywords, so code and comments in the description don't count.
fn closes(references: &Value, repo: &str) -> Vec<u64> {
    let mut found: Vec<u64> = list(references)
        .iter()
        .filter(|issue| {
            let place = &issue["repository"];
            let name = format!(
                "{}/{}",
                text(&place["owner"]["login"]),
                text(&place["name"])
            );
            name.eq_ignore_ascii_case(repo)
        })
        .filter_map(|issue| issue["number"].as_u64())
        .collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// Whether each PR that `pr` needs is on `main` or in `before`. `missing` are those not on `main`.
fn can_follow(pr: &Pr, before: &[Pr], missing: &[u64]) -> bool {
    pr.needs
        .iter()
        .all(|n| !missing.contains(n) || before.iter().any(|b| b.number == *n))
}

/// Orders PRs so that each comes after what it needs, else by number. Returns those that need a
/// missing PR which isn't in the list as well.
fn order(mut waiting: Vec<Pr>, missing: &[u64]) -> (Vec<Pr>, Vec<Pr>) {
    waiting.sort_by_key(|pr| pr.number);
    let mut ordered: Vec<Pr> = vec![];
    while let Some(next) = waiting
        .iter()
        .position(|pr| can_follow(pr, &ordered, missing))
    {
        ordered.push(waiting.remove(next));
    }
    (ordered, waiting)
}

/// A PR that can't merge, and why.
type Refused = (Pr, String);

/// Merges PRs in this order. Returns those that merged, and those that `merge` refused with its
/// reason. What needs a PR that didn't merge waits, and so does what needs that one.
fn merge_all(
    prs: Vec<Pr>,
    missing: &[u64],
    mut merge: impl FnMut(&Pr) -> Result<Option<String>>,
) -> Result<(Vec<Pr>, Vec<Refused>)> {
    let (mut merged, mut refused) = (vec![], vec![]);
    for pr in prs {
        if !can_follow(&pr, &merged, missing) {
            println!("#{}: waits, it needs a PR that didn't merge", pr.number);
        } else if let Some(why) = merge(&pr)? {
            println!("#{}: refused, {why}", pr.number);
            refused.push((pr, why));
        } else {
            merged.push(pr);
        }
    }
    Ok((merged, refused))
}

/// Which PR breaks a batch of `count` that fails. `passes` tells whether `main` plus that many of
/// its first PRs is green.
///
/// The gates pass with all PRs before this one and fail when it joins them. A later PR could have
/// repaired that. Finding out takes a run per PR, so we don't: `main` gets the repair first, and
/// the refused PR passes on its next try.
fn culprit(count: usize, mut passes: impl FnMut(usize) -> Result<bool>) -> Result<usize> {
    let (mut good, mut red) = (0, count);
    while red - good > 1 {
        let middle = usize::midpoint(good, red);
        if passes(middle)? {
            good = middle;
        } else {
            red = middle;
        }
    }
    if good == 0 && !passes(0)? {
        return Err("`main` itself fails the gates".into());
    }
    Ok(good)
}

fn gh(args: &[&str]) -> Result<Value> {
    let text = output("gh", args)?;
    serde_json::from_str(&text).map_err(|e| format!("gh {}: {e}", args.join(" ")))
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// The newest check. Opening a PR again starts a second one for the same commit.
fn newest(checks: &Value) -> Option<&Value> {
    list(&checks["check_runs"])
        .iter()
        .max_by_key(|check| check["id"].as_u64())
}

fn conclusion(checks: &Value) -> Option<String> {
    newest(checks)?["conclusion"].as_str().map(str::to_owned)
}

/// Whether a workflow run is CI of a PR at this commit. A run that somebody starts by hand has no
/// mutants.
fn is_ci(run: &Value, head: &str) -> bool {
    run["path"] == CI && run["event"] == "pull_request" && run["head_sha"] == head
}

/// What the job `gate` says it tested: the commit, and the numbers of the gates with a baseline.
/// Two notes mean that something else wrote one.
fn tested_note(notes: &Value) -> Option<(String, Value)> {
    let mut ours = list(notes).iter().filter(|note| note["title"] == TESTED);
    let (Some(note), None) = (ours.next(), ours.next()) else {
        return None;
    };
    let (commit, numbers) = note["message"].as_str()?.split_once(' ')?;
    let is_hash = commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit());
    let numbers = serde_json::from_str(numbers).ok()?;
    is_hash.then(|| (commit.to_owned(), numbers))
}

/// The status that counts for a context. GitHub gives the newest first.
fn latest_status<'a>(answer: &'a Value, context: &str) -> Option<&'a Value> {
    list(&answer["statuses"])
        .iter()
        .find(|status| status["context"] == context)
}

/// Whether the PR broke a batch after its last review. Setting `review` again gives it another try.
fn broke(statuses: &Value) -> bool {
    let id = |status: &Value| status["id"].as_u64();
    latest_status(statuses, "train").is_some_and(|train| {
        train["description"] == BREAKS && id(train) > latest_status(statuses, "review").and_then(id)
    })
}

/// The status that marks PR `number` as merged as `commit`. A status belongs to a commit, and
/// other PRs can hold that commit too.
fn landing(number: u64, commit: &str) -> String {
    format!("#{number}{LANDED}{commit}")
}

/// The commit on `main` that holds this commit of PR `number`, if a train merged that PR. Any
/// status counts, not only the newest: another PR at the same commit can land or fail after it.
fn landed(statuses: &Value, number: u64) -> Option<String> {
    let prefix = format!("#{number}{LANDED}");
    list(&statuses["statuses"])
        .iter()
        .filter(|s| s["context"] == "train" && s["state"] == "success")
        .find_map(|s| Some(s["description"].as_str()?.strip_prefix(&prefix)?.to_owned()))
}

/// When the owner added the label that the PR has now. Agents that use the owner's account look
/// the same.
fn label_added(events: &[&Value], owner: &str) -> Option<String> {
    let newest = events
        .iter()
        .filter(|e| e["event"] == "labeled" && e["label"]["name"] == LABEL)
        .max_by_key(|e| e["id"].as_u64())?;
    (newest["actor"]["login"] == owner).then(|| text(&newest["created_at"]))
}

/// Who closed the PR last, from its events.
fn closed_by<'a>(events: &[&'a Value]) -> Option<&'a str> {
    let newest = events
        .iter()
        .filter(|e| e["event"] == "closed")
        .max_by_key(|e| e["id"].as_u64())?;
    newest["actor"]["login"].as_str()
}

/// When the branch got the commit that it points at. A commit's own date can be anything.
fn pushed(activity: &Value, head: &str) -> Option<String> {
    let newest = list(activity).first()?;
    (newest["after"] == head).then(|| text(&newest["timestamp"]))
}

/// A PR that a train merged: its number, its commit, and the commit on `main`.
type Train = (u64, String, String);

struct Repo {
    name: String,
    owner: String,
}

impl Repo {
    fn new() -> Result<Self> {
        let repo = gh(&["repo", "view", "--json", "nameWithOwner,owner"])?;
        Ok(Self {
            name: text(&repo["nameWithOwner"]),
            owner: text(&repo["owner"]["login"]),
        })
    }

    fn api(&self, path: &str) -> Result<Value> {
        gh(&["api", &format!("repos/{}/{path}", self.name)])
    }

    fn open_prs(&self) -> Result<Vec<(Pr, Facts)>> {
        let fields = "number,title,body,headRefOid,headRefName,isDraft,isCrossRepository,labels,\
            closingIssuesReferences";
        let all = gh(&[
            "pr", "list", "--repo", &self.name, "--base", "main", "--state", "open", "--limit",
            "200", "--json", fields,
        ])?;
        let mut prs = vec![];
        for value in list(&all) {
            // The train's own.
            let branch = text(&value["headRefName"]);
            if branch.starts_with("train/") || branch.starts_with(BASELINES) {
                continue;
            }
            let body = text(&value["body"]);
            let mut pr = Pr {
                number: value["number"].as_u64().ok_or("a PR without a number")?,
                title: text(&value["title"]),
                head: text(&value["headRefOid"]),
                needs: needs(&body),
                closes: closes(&value["closingIssuesReferences"], &self.name),
                unreviewed: false,
                own_gates: false,
            };
            let facts = self.facts(&pr, value)?;
            pr.unreviewed = facts.record == Record::Excuse;
            pr.own_gates = has_own_gates(&facts);
            prs.push((pr, facts));
        }
        Ok(prs)
    }

    fn facts(&self, pr: &Pr, value: &Value) -> Result<Facts> {
        let checks = self.gate_checks(&pr.head)?;
        let statuses = self.statuses(&pr.head)?;
        let review = latest_status(&statuses, "review");
        let reviewed = review.is_some_and(|s| s["state"] == "success");
        let record = if reviewed {
            let mut trusted = reviewers(&statuses);
            trusted.push(&self.owner);
            let comments = self.comments(pr.number)?;
            let comments: Vec<&Value> = list(&comments).iter().flat_map(list).collect();
            review::record(&comments, &trusted, &text(&value["body"]))
        } else {
            Record::Missing
        };
        let labelled = list(&value["labels"]).iter().any(|l| l["name"] == LABEL);
        let (label_added, pushed) = if labelled {
            let branch = text(&value["headRefName"]);
            (
                self.label_added(pr.number)?,
                pushed(&self.activity(&branch)?, &pr.head),
            )
        } else {
            (None, None)
        };
        fetch(pr)?;
        let range = format!("origin/main...{}", pr.head);
        let (files, _) = changed_files(Path::new("."), &range)?;
        Ok(Facts {
            draft: value["isDraft"] == true,
            fork: value["isCrossRepository"] == true,
            gate: conclusion(&checks),
            reviewed,
            record,
            broke: broke(&statuses),
            landed: landed(&statuses, pr.number),
            label_added,
            pushed,
            files,
            title: pr.title.clone(),
        })
    }

    fn gate_checks(&self, head: &str) -> Result<Value> {
        self.api(&format!(
            "commits/{head}/check-runs?check_name=gate&app_id={ACTIONS}&per_page=100"
        ))
    }

    /// The numbers that CI measured, if it already passed on what this batch would land.
    ///
    /// Only the files count, not the commits: CI tests a merge commit that GitHub makes, and the
    /// train makes its own. The last PR of a stack holds the others, so any PR of the batch will do.
    fn tested(&self, prs: &[Pr], base: &str, commit: &str) -> Result<Option<Value>> {
        // Such a PR can change what the check `gate` means.
        let (files, _) = changed_files(Path::new("."), &format!("{base}..{commit}"))?;
        if files.iter().any(|file| is_protected(file)) {
            return Ok(None);
        }
        for pr in prs.iter().rev() {
            let Some((tested, measured)) = self.tested_by_ci(&pr.head)? else {
                continue;
            };
            output("git", &["fetch", "--quiet", "origin", &tested])?;
            let (files, _) = changed_files(Path::new("."), &format!("{tested}..{commit}"))?;
            // The baselines are the only files that just one comparison reads, so we repeat that.
            if files
                .iter()
                .all(|file| file.starts_with("gates/baselines/"))
                && baselines::hold(&measured, |gate| baseline_at(commit, gate)).is_ok()
            {
                println!("#{}: its CI tested the same files", pr.number);
                return Ok(Some(measured));
            }
        }
        Ok(None)
    }

    /// The merge commit that CI tested for this commit of a PR, and what it measured. Code from
    /// the PR runs in other jobs of CI, so it can't write the note, only the numbers in it.
    fn tested_by_ci(&self, head: &str) -> Result<Option<(String, Value)>> {
        let checks = self.gate_checks(head)?;
        let Some(check) = newest(&checks).filter(|check| check["conclusion"] == "success") else {
            return Ok(None);
        };
        let suite = &check["check_suite"]["id"];
        let runs = self.api(&format!("actions/runs?check_suite_id={suite}"))?;
        if !list(&runs["workflow_runs"]).iter().any(|r| is_ci(r, head)) {
            return Ok(None);
        }
        let notes = self.api(&format!("check-runs/{}/annotations", check["id"]))?;
        Ok(tested_note(&notes))
    }

    /// Starts a workflow on `main`.
    fn start(&self, workflow: &str) -> Result {
        let args = [
            "workflow", "run", workflow, "--repo", &self.name, "--ref", "main",
        ];
        output("gh", &args).map(|_| ())
    }

    fn train_pr(&self, url: &str) -> Result<Value> {
        gh(&[
            "pr",
            "view",
            url,
            "--repo",
            &self.name,
            "--json",
            "state,mergeCommit",
        ])
    }

    /// Every status of a commit, newest first. `commits/<sha>/status` keeps only the newest of
    /// each context, and two PRs at one commit each need their landing.
    fn statuses(&self, head: &str) -> Result<Value> {
        let path = format!("repos/{}/commits/{head}/statuses?per_page=100", self.name);
        // `--slurp` gives one array per page.
        let pages = gh(&["api", "--paginate", "--slurp", &path])?;
        let all: Vec<&Value> = list(&pages).iter().flat_map(list).collect();
        Ok(json!({ "statuses": all }))
    }

    fn label_added(&self, number: u64) -> Result<Option<String>> {
        let path = format!("repos/{}/issues/{number}/events", self.name);
        // `--slurp` gives one array per page.
        let pages = gh(&["api", "--paginate", "--slurp", &path])?;
        let events: Vec<&Value> = list(&pages).iter().flat_map(list).collect();
        Ok(label_added(&events, &self.owner))
    }

    /// The last change of a branch.
    fn activity(&self, branch: &str) -> Result<Value> {
        let path = format!("repos/{}/activity", self.name);
        let branch = format!("ref=refs/heads/{branch}");
        gh(&[
            "api",
            "--method",
            "GET",
            &path,
            "-f",
            &branch,
            "-f",
            "per_page=1",
        ])
    }

    /// Which of the PRs that these need aren't on `main`: open, closed, or merged into another
    /// branch.
    fn missing(&self, prs: &[Pr]) -> Vec<u64> {
        let mut needs: Vec<u64> = prs.iter().flat_map(|pr| pr.needs.clone()).collect();
        needs.sort_unstable();
        needs.dedup();
        needs.retain(|n| !self.is_on_main(*n));
        needs
    }

    /// Which of these numbers are issues, not PRs. GitHub lists PRs as issues too, with a link.
    fn issues(&self, numbers: &[u64]) -> Vec<u64> {
        numbers
            .iter()
            .copied()
            .filter(|n| {
                self.api(&format!("issues/{n}"))
                    .is_ok_and(|issue| issue.get("pull_request").is_none_or(Value::is_null))
            })
            .collect()
    }

    fn is_on_main(&self, number: u64) -> bool {
        // An issue or a wrong number isn't on `main` either. Whoever wrote it can correct it.
        let Ok(pr) = self.api(&format!("pulls/{number}")) else {
            return false;
        };
        // A squash leaves the head out of `main`.
        if pr["merged"] == true {
            return main_has(&text(&pr["head"]["sha"])) || main_has(&text(&pr["merge_commit_sha"]));
        }
        // The train merged it as a part of a batch.
        self.statuses(&text(&pr["head"]["sha"]))
            .is_ok_and(|s| landed(&s, number).is_some_and(|commit| main_has(&commit)))
    }

    /// Marks a PR that a train merged as `commit`, comments where, and closes it. The status comes
    /// first: with it, no train takes the PR again, and PRs that need it can go. If this stops
    /// halfway, the PR is still open and the next train does it again.
    fn finish(&self, number: u64, head: &str, commit: &str) -> Result {
        self.set_status(head, "train", "success", &landing(number, commit))?;
        if !self.is_at(number, head)? {
            println!("#{number}: stays open, it has new commits");
            return Ok(());
        }
        // Before the close: no train looks at a closed PR again. A retry finds the comment.
        let comment = format!("Merged by the train as {commit}.");
        if !self.has_comment(number, &comment)? {
            self.pr("comment", number, &["--body", &comment])?;
        }
        self.pr("close", number, &[])?;
        // GitHub can't close only a certain commit. A push right before the close isn't on `main`.
        if !self.is_at(number, head)? {
            println!("#{number}: opens again, it has new commits");
            return self.pr("reopen", number, &[]);
        }
        Ok(())
    }

    /// One array per page.
    fn comments(&self, number: u64) -> Result<Value> {
        let path = format!("repos/{}/issues/{number}/comments?per_page=100", self.name);
        gh(&["api", "--paginate", "--slurp", &path])
    }

    fn has_comment(&self, number: u64, body: &str) -> Result<bool> {
        Ok(list(&self.comments(number)?)
            .iter()
            .flat_map(list)
            .any(|c| c["body"] == body))
    }

    /// What the recent trains merged: each PR and commit that they carried, and the commit on
    /// `main`. Read from that commit's message: anyone can edit a PR's description later.
    fn merged_trains(&self) -> Result<Vec<Train>> {
        let all = gh(&[
            "pr",
            "list",
            "--repo",
            &self.name,
            "--base",
            "main",
            "--state",
            "merged",
            "--limit",
            "20",
            "--json",
            "headRefName,mergeCommit",
        ])?;
        let mut found = vec![];
        for value in list(&all) {
            let commit = text(&value["mergeCommit"]["oid"]);
            if !text(&value["headRefName"]).starts_with("train/")
                || commit.is_empty()
                || !main_has(&commit)
            {
                continue;
            }
            let message = output("git", &["log", "-1", "--format=%B", &commit])?;
            for (number, head) in carried(&message) {
                found.push((number, head, commit.clone()));
            }
        }
        Ok(found)
    }

    /// The PRs that a train closed with a commit that isn't on `main`, and then couldn't open
    /// again. Only the most recent ones: this repairs what the last trains left.
    fn closed_too_early(&self, trains: &[Train]) -> Result<Vec<u64>> {
        let all = gh(&[
            "pr",
            "list",
            "--repo",
            &self.name,
            "--base",
            "main",
            "--state",
            "closed",
            "--search",
            "is:unmerged sort:updated-desc",
            "--limit",
            "20",
            "--json",
            "number,headRefName",
        ])?;
        let mut found = vec![];
        for value in list(&all) {
            if text(&value["headRefName"]).starts_with("train/") {
                continue;
            }
            let number = value["number"].as_u64().ok_or("a PR without a number")?;
            if self.is_closed_too_early(number, trains)? {
                found.push(number);
            }
        }
        Ok(found)
    }

    fn is_closed_too_early(&self, number: u64, trains: &[Train]) -> Result<bool> {
        let pr = self.api(&format!("pulls/{number}"))?;
        if pr["state"] != "closed" || pr["merged"] == true {
            return Ok(false);
        }
        let head = text(&pr["head"]["sha"]);
        // The train closes a PR only after it marked its commit as landed. Another commit means
        // a push came right before the close.
        if landed(&self.statuses(&head)?, number).is_some() {
            return Ok(false);
        }
        let path = format!("repos/{}/issues/{number}/events", self.name);
        let pages = gh(&["api", "--paginate", "--slurp", &path])?;
        let events: Vec<&Value> = list(&pages).iter().flat_map(list).collect();
        if closed_by(&events) != Some(BOT) {
            return Ok(false);
        }
        // Other workflows close PRs as the same bot. The train marks a commit first.
        self.landed_before(number, &head, trains)
    }

    /// Whether a train landed an earlier commit of the PR.
    fn landed_before(&self, number: u64, head: &str, trains: &[Train]) -> Result<bool> {
        // A force-push takes that commit out of the PR. The train's commit on `main` still names it.
        if trains.iter().any(|(n, h, _)| *n == number && h != head) {
            return Ok(true);
        }
        let path = format!("repos/{}/pulls/{number}/commits", self.name);
        let pages = gh(&["api", "--paginate", "--slurp", &path])?;
        let commits: Vec<&Value> = list(&pages).iter().flat_map(list).collect();
        // A push right before the close adds a few commits, not more. A stacked PR holds the
        // commits of the PR below it, so the status must name this PR.
        for commit in commits.iter().rev().take(10) {
            if landed(&self.statuses(&text(&commit["sha"]))?, number).is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Opens a PR again that a train closed too early, if it is still closed.
    fn reopen(&self, number: u64, trains: &[Train]) -> Result {
        if !self.is_closed_too_early(number, trains)? {
            return Ok(());
        }
        println!("#{number}: opens again, it has commits that aren't on `main`");
        self.pr("reopen", number, &[])
    }

    /// Whether this is still the last commit of the PR.
    fn is_at(&self, number: u64, head: &str) -> Result<bool> {
        Ok(self.api(&format!("pulls/{number}"))?["head"]["sha"] == head)
    }

    fn pr(&self, action: &str, number: u64, more: &[&str]) -> Result {
        let number = number.to_string();
        let mut args = vec!["pr", action, &number, "--repo", &self.name];
        args.extend(more);
        output("gh", &args).map(|_| ())
    }

    fn set_status(&self, head: &str, context: &str, state: &str, why: &str) -> Result {
        if self.has_status(head, context, state, why)? {
            return Ok(());
        }
        self.post_status(head, context, state, &short(why))
    }

    fn has_status(&self, head: &str, context: &str, state: &str, why: &str) -> Result<bool> {
        let why = short(why);
        let same = |s: &Value| s["state"] == state && s["description"] == why.as_str();
        Ok(latest_status(&self.statuses(head)?, context).is_some_and(same))
    }

    /// Whether the job `land` has something to do.
    fn has_work(&self, batch: &Value) -> Result<bool> {
        if ["prs", "landed", "reopen"]
            .iter()
            .any(|k| !list(&batch[k]).is_empty())
        {
            return Ok(true);
        }
        for refused in list(&batch["refused"]) {
            let (head, why) = (text(&refused["head"]), text(&refused["why"]));
            if !self.has_status(&head, "train", "failure", &why)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn post_status(&self, head: &str, context: &str, state: &str, why: &str) -> Result {
        let path = format!("repos/{}/statuses/{head}", self.name);
        let fields = [
            format!("state={state}"),
            format!("context={context}"),
            format!("description={why}"),
        ];
        output(
            "gh",
            &[
                "api", &path, "-f", &fields[0], "-f", &fields[1], "-f", &fields[2],
            ],
        )
        .map(|_| ())
    }
}

/// As much of a description as GitHub takes.
fn short(why: &str) -> String {
    why.chars().take(140).collect()
}

/// Lists all files that a range of commits touches, and those that are new.
fn changed_files(folder: &Path, range: &str) -> Result<(Vec<String>, Vec<String>)> {
    let list = |options: &[&str]| -> Result<Vec<String>> {
        let mut args = vec!["diff", "--name-only", "-z"];
        args.extend(options);
        args.push(range);
        let list = git(folder, &args)?;
        Ok(list
            .split('\0')
            .filter(|f| !f.is_empty())
            .map(str::to_owned)
            .collect())
    };
    // A renamed file counts as two, so a protected one can't move away.
    let files = list(&["--no-renames"])?;
    // A file with the content of an old one isn't new. Only exact matches count: change files are
    // short, so two different ones can look alike.
    let added = list(&[
        "--diff-filter=A",
        "--find-copies=100%",
        "--find-copies-harder",
    ])?;
    Ok((files, added))
}

/// All files that a range of commits touches, with how many lines it adds and removes. A file that
/// isn't text counts as too many.
fn changed_lines(folder: &Path, range: &str) -> Result<Vec<(String, u64)>> {
    let list = git(folder, &["diff", "--numstat", "--no-renames", "-z", range])?;
    let line = |line: &str| {
        let mut parts = line.splitn(3, '\t');
        let mut count = || parts.next().and_then(|n| n.parse::<u64>().ok());
        let lines = count()
            .zip(count())
            .map_or(u64::MAX, |(new, old)| new + old);
        Some((parts.next()?.to_owned(), lines))
    };
    list.split('\0')
        .filter(|l| !l.is_empty())
        .map(|l| line(l).ok_or_else(|| format!("git diff: a strange line: {l}")))
        .collect()
}

fn fetch(pr: &Pr) -> Result {
    output("git", &["fetch", "--quiet", "origin", &pr.head]).map(|_| ())
}

/// Whether a commit is on `main`, as of the last fetch.
fn main_has(commit: &str) -> bool {
    let args = ["merge-base", "--is-ancestor", commit, "origin/main"];
    output("git", &args).is_ok()
}

fn fetch_main() -> Result<String> {
    output(
        "git",
        &[
            "fetch",
            "--quiet",
            "origin",
            "+refs/heads/main:refs/remotes/origin/main",
        ],
    )?;
    output("git", &["rev-parse", "origin/main"])
}

fn git(folder: &Path, args: &[&str]) -> Result<String> {
    let folder = folder.display().to_string();
    let mut all = vec!["-C", &folder];
    // Merge commits need an author.
    all.extend([
        "-c",
        "user.name=kepler-train",
        "-c",
        "user.email=train@localhost",
    ]);
    all.extend(args);
    output("git", &all)
}

/// The checkout that this program works on, and its build folder.
fn here() -> Result<(PathBuf, PathBuf)> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
    // Absolute, because the gates run in another folder.
    let target = root.join(target);
    Ok((root, target))
}

/// A checkout of its own, where the train puts a batch together.
struct Workshop {
    root: PathBuf,
    folder: PathBuf,
    target: PathBuf,
    /// A copy of this program. The gates build it again from the batch, in the same place, so the
    /// original is gone or changed after the first run.
    program: PathBuf,
}

impl Workshop {
    fn new((root, target): (PathBuf, PathBuf), commit: &str) -> Result<Self> {
        // Before the checkout, which nothing removes if this fails.
        let name = format!("train-xtask{}", std::env::consts::EXE_SUFFIX);
        let program = target.join(name);
        // macOS kills a program whose file was overwritten after it ran, so make a new file.
        let _ = std::fs::remove_file(&program);
        std::fs::create_dir_all(&target)
            .and_then(|()| std::env::current_exe())
            .and_then(|this| std::fs::copy(this, &program))
            .map_err(|e| format!("can't copy this program: {e}"))?;
        let folder = target.join("train");
        let path = folder.display().to_string();
        let _ = git(&root, &["worktree", "remove", "--force", &path]);
        git(
            &root,
            &["worktree", "add", "--detach", "--quiet", &path, commit],
        )?;
        Ok(Self {
            root,
            folder,
            target,
            program,
        })
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        git(&self.folder, args)
    }

    /// Adds a PR to the batch. Returns why not, if it can't.
    fn add(&self, pr: &Pr) -> Result<Option<String>> {
        let before = self.git(&["rev-parse", "HEAD"])?;
        if !self.merge(pr)? {
            return Ok(Some("it conflicts with `main` or the batch".into()));
        }
        // Only what the PR adds to the batch counts. A stacked PR holds the change file of the one
        // below it, and git merges the same new file twice without a conflict.
        let range = format!("{before}..HEAD");
        let (files, added) = changed_files(&self.folder, &range)?;
        let mut judged = changes::judge(&pr.title, &files, &added);
        if pr.unreviewed {
            let lines = changed_lines(&self.folder, &range)?;
            judged = judged.and_then(|()| review::can_skip(&pr.title, &lines));
        }
        let refused = judged.err();
        if refused.is_some() {
            self.go_to(&before)?;
        }
        Ok(refused)
    }

    /// Merges a PR. Returns `false` if it conflicts.
    fn merge(&self, pr: &Pr) -> Result<bool> {
        let message = format!("Merge #{}: {}", pr.number, pr.title);
        if self
            .git(&["merge", "--no-ff", "--quiet", "-m", &message, &pr.head])
            .is_ok()
        {
            return Ok(true);
        }
        let conflicts = self.git(&["diff", "--name-only", "--diff-filter=U"])?;
        if conflicts == "Cargo.lock" {
            // Generated, so generate it: keep the versions we have, add what is missing.
            self.git(&["checkout", "--ours", "Cargo.lock"])?;
            let mut update = command("cargo", &["update", "--workspace", "--quiet"]);
            if show_command(self.inside(&mut update)).is_ok() {
                self.git(&["add", "Cargo.lock"])?;
                self.git(&["commit", "--quiet", "-m", &message])?;
                return Ok(true);
            }
        }
        self.git(&["reset", "--hard", "--quiet", "HEAD"])?;
        Ok(false)
    }

    fn inside<'a>(&self, command: &'a mut std::process::Command) -> &'a mut std::process::Command {
        command
            .current_dir(&self.folder)
            .env("CARGO_TARGET_DIR", &self.target)
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
    }

    fn go_to(&self, commit: &str) -> Result {
        self.git(&["reset", "--hard", "--quiet", commit])?;
        self.git(&["clean", "-fdq"]).map(|_| ())
    }

    /// Runs the gates on what is in the folder: those of this program, or with `own` those that are
    /// in the folder. They only say whether they pass. This program still decides what that means.
    fn gate(&self, own: bool) -> Result<bool> {
        // The mutants ran in the gate of each PR.
        let args = ["gate", "--no-mutants"];
        let mut gate = if own {
            println!("with the gates of the batch, which has the label `{LABEL}`");
            let build = ["run", "--quiet", "--locked", "--package", "xtask", "--"];
            command("cargo", &[&build[..], &args].concat())
        } else {
            command(&self.program.display().to_string(), &args)
        };
        // Gates that can't start say nothing about a PR.
        let status = self.inside(&mut gate).status();
        Ok(status
            .map_err(|e| format!("can't run the gates: {e}"))?
            .success())
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        let path = self.folder.display().to_string();
        let _ = git(&self.root, &["worktree", "remove", "--force", &path]);
    }
}

/// Chooses the PRs and merges them, one merge commit each. Runs no code from them.
fn assemble(repo: &Repo) -> Result<Value> {
    let base = fetch_main()?;
    let trains = repo.merged_trains()?;
    // A failure here must not stop the train.
    let reopen = repo.closed_too_early(&trains).unwrap_or_else(|why| {
        println!("can't look for closed PRs to open again: {why}");
        vec![]
    });
    let (mut ready, mut refused, mut landed) = (vec![], vec![], vec![]);
    let refusal = |pr: &Pr, why: &str, ready: bool| {
        json!({
            "number": pr.number,
            "head": pr.head,
            "title": pr.title,
            "unreviewed": pr.unreviewed,
            "is_ready": ready,
            "why": why,
        })
    };
    for (pr, mut facts) in repo.open_prs()? {
        // A train merged it, but couldn't set its status.
        if facts.landed.is_none() {
            facts.landed = trains
                .iter()
                .find(|(number, head, _)| *number == pr.number && *head == pr.head)
                .map(|(.., commit)| commit.clone());
        }
        if let Some(commit) = facts.landed.as_ref().filter(|c| main_has(c)) {
            landed.push(json!({ "number": pr.number, "head": pr.head, "commit": commit }));
        }
        match judge(&facts) {
            Verdict::Ready => {
                println!("#{}: ready", pr.number);
                ready.push(pr);
            }
            Verdict::Wait(why) => println!("#{}: waits, {why}", pr.number),
            Verdict::Refuse(why) => {
                println!("#{}: refused, {why}", pr.number);
                refused.push(refusal(&pr, &why, false));
            }
        }
    }
    let missing = still_missing(repo.missing(&ready), &landed);
    let (ready, blocked) = order(ready, &missing);
    let issues = if blocked.is_empty() {
        vec![]
    } else {
        repo.issues(&missing)
    };
    for pr in blocked {
        println!("#{}: waits, {}", pr.number, blocked_why(&pr, &issues));
    }
    let mut merged = vec![];
    let mut commit = String::new();
    if !ready.is_empty() {
        let shop = Workshop::new(here()?, &base)?;
        let (good, bad) = merge_all(ready, &missing, |pr| shop.add(pr))?;
        merged = good;
        refused.extend(bad.iter().map(|(pr, why)| refusal(pr, why, true)));
        if !merged.is_empty() {
            commit = shop.git(&["rev-parse", "HEAD"])?;
            // Keeps the commit after the folder is gone.
            git(&shop.root, &["update-ref", REF, &commit])?;
        }
    }
    let tested = if merged.is_empty() {
        None
    } else {
        // Without an answer, the train tests as usual.
        repo.tested(&merged, &base, &commit).unwrap_or_else(|why| {
            println!("can't tell what CI tested: {why}");
            None
        })
    };
    let prs = merged.iter().map(|pr| {
        json!({
            "number": pr.number,
            "head": pr.head,
            "title": pr.title,
            "brings_gates": pr.own_gates,
        })
    });
    Ok(json!({
        "base": base,
        "commit": commit,
        "tested": tested,
        "prs": prs.collect::<Vec<_>>(),
        "refused": refused,
        "landed": landed,
        "reopen": reopen,
    }))
}

/// Leaves out the PRs that landed, though their commit has no status yet that says so.
fn still_missing(mut missing: Vec<u64>, landed: &[Value]) -> Vec<u64> {
    missing.retain(|n| !landed.iter().any(|l| l["number"] == *n));
    missing
}

const REF: &str = "refs/train/batch";

/// Runs the gates on a batch. Returns the PR that breaks it, if one does.
fn examine(
    batch: &Value,
    shop: &Workshop,
    gate: impl Fn(&Workshop, bool) -> Result<bool>,
) -> Result<Option<u64>> {
    let prs = list(&batch["prs"]);
    let passes = |count: usize| {
        // Each PR is one merge commit, so the batch without its last PR is the first parent.
        let commit = format!("{}~{}", text(&batch["commit"]), prs.len() - count);
        shop.go_to(&commit)?;
        println!("\n== testing main {}", numbers(&prs[..count]));
        // Only `pick` says who may bring gates, and it runs no code from a PR.
        let own = prs[..count].iter().any(|pr| pr["brings_gates"] == true);
        gate(shop, own)
    };
    // This run decides what lands, so it comes first, before code from another batch ran here.
    if passes(prs.len())? {
        return Ok(None);
    }
    let at = culprit(prs.len(), passes)?;
    Ok(prs[at]["number"].as_u64())
}

fn numbers(prs: &[Value]) -> String {
    let all: Vec<String> = prs.iter().map(|pr| format!("#{}", pr["number"])).collect();
    all.join(", ")
}

pub fn dry_run() -> Result {
    let batch = assemble(&Repo::new()?)?;
    let prs = list(&batch["prs"]);
    if prs.is_empty() {
        println!("dry run: nothing to merge");
        return Ok(());
    }
    if batch["tested"].is_object() {
        println!("dry run: would merge {} without a test", numbers(prs));
        return Ok(());
    }
    let shop = Workshop::new(here()?, &text(&batch["commit"]))?;
    match examine(&batch, &shop, Workshop::gate)? {
        None => println!("dry run: would merge {}", numbers(prs)),
        Some(number) => println!("dry run: would refuse #{number} and try again without it"),
    }
    Ok(())
}

pub fn pick(bundle: &str) -> Result {
    let repo = Repo::new()?;
    let batch = assemble(&repo)?;
    let (base, commit) = (text(&batch["base"]), text(&batch["commit"]));
    if !commit.is_empty() {
        pack(Path::new("."), bundle, &base)?;
    }
    let yes = |is: bool| if is { "yes" } else { "" };
    set_output("batch", &batch.to_string())?;
    set_output("tested", yes(batch["tested"].is_object()))?;
    set_output("work", yes(repo.has_work(&batch)?))?;
    set_output("commit", &commit)
}

pub fn test(bundle: &str) -> Result {
    let batch = picked()?;
    let (root, target) = here()?;
    let commit = text(&batch["commit"]);
    unpack(&root, bundle, &commit)?;
    let shop = Workshop::new((root, target), &commit)?;
    // A cached build folder can hold numbers of another run.
    baselines::take_measured(&shop.target)?;
    let Some(number) = examine(&batch, &shop, Workshop::gate)? else {
        // The whole batch ran last. `land` makes the baselines stricter with its numbers.
        let measured = baselines::take_measured(&shop.target)?;
        return set_output("measured", &measured.to_string());
    };
    set_output("culprit", &number.to_string())?;
    Err(format!("the gates fail with #{number}"))
}

fn pack(root: &Path, bundle: &str, base: &str) -> Result {
    let range = format!("{base}..{REF}");
    git(root, &["bundle", "create", "--quiet", bundle, &range]).map(|_| ())
}

/// Gets the picked commit from a bundle. Code from a PR could have replaced the bundle, so only
/// the hash counts.
fn unpack(root: &Path, bundle: &str, commit: &str) -> Result {
    let spec = format!("+{REF}:{REF}");
    git(root, &["fetch", "--quiet", bundle, &spec])?;
    if git(root, &["rev-parse", REF])? == commit {
        Ok(())
    } else {
        Err(format!(
            "the bundle doesn't hold {commit}, which was picked"
        ))
    }
}

/// Passes a value to the next job.
fn set_output(name: &str, value: &str) -> Result {
    let line = format!("{name}={value}\n");
    let Some(file) = std::env::var_os("GITHUB_OUTPUT") else {
        print!("{line}");
        return Ok(());
    };
    std::fs::OpenOptions::new()
        .append(true)
        .open(file)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .map_err(|e| format!("GITHUB_OUTPUT: {e}"))
}

fn from_job(name: &str) -> String {
    std::env::var(name).unwrap_or_default()
}

/// The batch that the job `pick` chose. It comes as a job output, which no other job can change.
/// An artifact can be replaced by the job `test`.
fn picked() -> Result<Value> {
    serde_json::from_str(&from_job("BATCH")).map_err(|e| format!("BATCH: {e}"))
}

/// The PR of this batch that the job `test` blames.
fn blamed<'a>(batch: &'a Value, culprit: &str) -> Option<&'a Value> {
    let number: u64 = culprit.parse().ok()?;
    list(&batch["prs"]).iter().find(|pr| pr["number"] == number)
}

pub fn land(bundle: &str) -> Result {
    let batch = picked()?;
    let repo = Repo::new()?;
    // What an earlier train merged but couldn't close. A failure here must not stop this train.
    let mut closed = Ok(());
    for pr in list(&batch["landed"]) {
        let number = pr["number"].as_u64().ok_or("a PR without a number")?;
        closed = closed.and(repo.finish(number, &text(&pr["head"]), &text(&pr["commit"])));
    }
    // What an earlier train closed but couldn't open again.
    let reopen = list(&batch["reopen"]);
    if !reopen.is_empty() {
        // Names what a force-push took out of a PR.
        match fetch_main().and_then(|_| repo.merged_trains()) {
            Ok(trains) => {
                for number in reopen.iter().filter_map(Value::as_u64) {
                    closed = closed.and(repo.reopen(number, &trains));
                }
            }
            Err(why) => closed = closed.and(Err(why)),
        }
    }
    land_batch(&repo, &batch, bundle).and(closed)
}

/// Tells the PRs that `pick` refused, if the reason still holds.
fn refuse(repo: &Repo, batch: &Value) -> Result {
    let refused = list(&batch["refused"]);
    if refused.is_empty() {
        return Ok(());
    }
    let main_moved = fetch_main()? != text(&batch["base"]);
    let open = repo.open_prs()?;
    let mut is_ready = false;
    for refused in refused {
        let now = open.iter().find(|(pr, _)| refused["number"] == pr.number);
        if let Some(why) = still_refused(refused, now, main_moved) {
            repo.set_status(&text(&refused["head"]), "train", "failure", &why)?;
        } else {
            println!("#{}: not refused any more", refused["number"]);
            is_ready |= now.is_some_and(|(_, facts)| judge(facts) == Verdict::Ready);
        }
    }
    if is_ready {
        // A label starts no train, and an event during this one can be dropped.
        repo.start("train.yml")?;
    }
    Ok(())
}

fn land_batch(repo: &Repo, batch: &Value, bundle: &str) -> Result {
    refuse(repo, batch)?;
    let wanted = list(&batch["prs"]);
    if wanted.is_empty() {
        println!("nothing to merge");
        return Ok(());
    }
    if from_job("TEST_RESULT") != "success" && !batch["tested"].is_object() {
        let pr = blamed(batch, &from_job("CULPRIT"))
            .ok_or("the gates didn't pass, and no PR is to blame. See the job `test`")?;
        println!("#{}: refused, it breaks the batch", pr["number"]);
        // Always a new status: the next train compares its age with the review's.
        repo.post_status(&text(&pr["head"]), "train", "failure", BREAKS)?;
        // The rest gets a new machine. This ends, because each round leaves out one more PR.
        return repo.start("train.yml");
    }
    match land_tested(repo, batch, bundle)? {
        End::Merged(commit) => {
            let tightened = tighten(repo, batch, &commit);
            // After the baselines, so that it starts with them.
            renew_cache(repo, &text(&batch["base"]), &text(&batch["commit"])).and(tightened)
        }
        End::Changed(why) => {
            println!("{why}. The next train tests what is ready now");
            // Nothing else may start one, and other PRs of the batch can be ready.
            repo.start("train.yml")
        }
    }
}

/// Starts CI on `main` if a batch changed what the build cache depends on. Only CI on `main` writes
/// that cache, and what a workflow merges doesn't start CI by itself. Without this, each PR builds
/// the new dependencies again, which took ten minutes.
fn renew_cache(repo: &Repo, base: &str, commit: &str) -> Result {
    let (files, _) = changed_files(Path::new("."), &format!("{base}..{commit}"))?;
    if !changes_cache(&files) {
        return Ok(());
    }
    println!("the dependencies changed, so CI on `main` renews the build cache");
    repo.start("ci.yml")
}

/// The files in the key of the cache, see `.github/actions/setup/action.yml`.
fn changes_cache(files: &[String]) -> bool {
    files
        .iter()
        .any(|file| file == "Cargo.lock" || file == "rust-toolchain.toml")
}

/// How it went with a batch that passed the gates.
enum End {
    /// As this commit, which is what the gates tested.
    Merged(String),
    /// The batch is out of date, for this reason. `main` is as it was.
    Changed(String),
}

fn land_tested(repo: &Repo, batch: &Value, bundle: &str) -> Result<End> {
    let wanted = list(&batch["prs"]);
    let (base, commit) = (text(&batch["base"]), text(&batch["commit"]));
    if fetch_main()? != base {
        return Ok(End::Changed("`main` moved".into()));
    }

    // Time passed since they were picked.
    let open = repo.open_prs()?;
    let mut prs = vec![];
    for value in wanted {
        // The title decides whether it needs a change file, and only `pick` looks for that.
        let found = open.iter().find(|(pr, _)| {
            value["number"] == pr.number
                && value["head"] == pr.head.as_str()
                && value["title"] == pr.title.as_str()
        });
        match found {
            Some((pr, facts)) if judge(facts) == Verdict::Ready => prs.push(pr.clone()),
            _ => return Ok(End::Changed(format!("#{} changed", value["number"]))),
        }
    }
    // Their status can still be missing, if GitHub was down above.
    let missing = still_missing(repo.missing(&prs), list(&batch["landed"]));
    if let Some(at) = (0..prs.len()).find(|&at| !can_follow(&prs[at], &prs[..at], &missing)) {
        let why = format!("#{} needs a PR that isn't before it", prs[at].number);
        return Ok(End::Changed(why));
    }
    unpack(Path::new("."), bundle, &commit)?;

    let branch = format!("train/{}", &commit[..10]);
    output(
        "git",
        &[
            "push",
            "--quiet",
            "origin",
            &format!("{commit}:refs/heads/{branch}"),
        ],
    )?;
    // PRs that a workflow opens don't start CI. The gates ran on this very commit.
    repo.set_status(
        &commit,
        "gate",
        "success",
        "the gates passed on these files",
    )?;
    // `main` can require this one too. Only reviewed PRs are in the batch, see `judge` above.
    repo.set_status(&commit, "review", "success", "all its PRs were reviewed")?;
    let numbers = numbers(wanted);
    let (title, body) = (title(&prs), describe(&prs));
    let url = output(
        "gh",
        &[
            "pr", "create", "--repo", &repo.name, "--base", "main", "--head", &branch, "--title",
            &title, "--body", &body,
        ],
    )?;
    let merged = merge_pr(repo, &url, &base, &commit, [&title, &body]);
    if !matches!(merged, Ok(Some(_))) {
        // Fails if it merged after all.
        let _ = output("gh", &["pr", "close", &url]);
    }
    delete_branch(&branch);
    let Some(merged) = merged? else {
        return Ok(End::Changed("`main` moved".into()));
    };
    // One that fails must not stop the others, or the alarm below.
    let mut problem = Ok(());
    // Without an answer from GitHub, we don't know the commit.
    for pr in prs.iter().filter(|_| !merged.commit.is_empty()) {
        problem = problem.and(repo.finish(pr.number, &pr.head, &merged.commit));
    }
    if !merged.tested {
        // What a workflow merges doesn't start CI by itself.
        let ci = match repo.start("ci.yml") {
            Ok(()) => "CI now runs the gates on it".into(),
            Err(why) => format!("and CI didn't start, run it by hand: {why}"),
        };
        return Err(format!(
            "{url} merged, but `main` isn't what the train tested: it moved at the same time. {ci}"
        ));
    }
    println!("merged {numbers} with {url}");
    problem.map(|()| End::Merged(merged.commit))
}

/// After a merge, writes the numbers that got better to `gates/baselines`, through a PR of its own.
///
/// The numbers come from the job `test` or from CI, which ran code from PRs. So this only ever makes a
/// baseline stricter: a fake number can block PRs until the owner fixes it, but it can't let worse
/// code in. The PR changes nothing but baselines, so it needs no label, and the gates pass on it
/// by construction: these very numbers were measured on this very tree.
fn tighten(repo: &Repo, batch: &Value, merged: &str) -> Result {
    let measured = match (&batch["tested"], from_job("MEASURED")) {
        (tested @ Value::Object(_), _) => tested.clone(),
        (_, text) if text.is_empty() => return Ok(()),
        (_, text) => serde_json::from_str(&text).map_err(|e| format!("MEASURED: {e}"))?,
    };
    let Some(base) = tested_main(merged, &fetch_main()?) else {
        println!("`main` moved since the merge, the baselines stay as they were");
        return Ok(());
    };
    let changed = baselines::tightened(&measured, |gate| baseline_at(base, gate))?;
    if changed.is_empty() {
        println!("no baseline got stricter");
        return Ok(());
    }
    let mut body = format!(
        "The gates measured better numbers with {}. They are the new baselines:\n",
        numbers(list(&batch["prs"]))
    );
    let mut files = vec![];
    for (gate, before, after) in &changed {
        body += &format!("\n{}:\n", gate.what);
        for line in baselines::changes(gate, before, after) {
            body += &format!("\n- {line}");
        }
        body += "\n";
        files.push((gate.file(), baselines::show(after)));
    }
    let commit = commit_files(base, &files, "chore(baselines): make them stricter")?;
    let branch = format!("{BASELINES}{}", &commit[..10]);
    let title = format!(
        "chore(baselines): stricter after {}",
        numbers(list(&batch["prs"]))
    );
    output(
        "git",
        &[
            "push",
            "--quiet",
            "origin",
            &format!("{commit}:refs/heads/{branch}"),
        ],
    )?;
    repo.set_status(
        &commit,
        "gate",
        "success",
        "only baselines, measured on these files",
    )?;
    repo.set_status(
        &commit,
        "review",
        "success",
        "only baselines, which only get stricter",
    )?;
    let url = output(
        "gh",
        &[
            "pr", "create", "--repo", &repo.name, "--base", "main", "--head", &branch, "--title",
            &title, "--body", &body,
        ],
    )?;
    let merged = merge_pr(repo, &url, base, &commit, [&title, &body]);
    if !matches!(merged, Ok(Some(_))) {
        let _ = output("gh", &["pr", "close", &url]);
    }
    delete_branch(&branch);
    match merged? {
        Some(_) => {
            println!("baselines stricter with {url}");
            Ok(())
        }
        // The next merge measures again.
        None => Err(format!(
            "{url}: `main` moved, the baselines stay as they were"
        )),
    }
}

/// The baseline of a gate in a commit.
fn baseline_at(commit: &str, gate: &baselines::Gate) -> Result<baselines::Values> {
    let spec = format!("{commit}:{}", gate.file().display());
    match output("git", &["show", &spec]) {
        Ok(text) => baselines::parse(&text),
        // A new gate.
        Err(_) => Ok(baselines::Values::new()),
    }
}

/// The base for new baselines: the commit that merged, if `main` is still there. The numbers were
/// measured on that tree, not on what came after.
fn tested_main<'a>(merged: &'a str, main: &str) -> Option<&'a str> {
    (!merged.is_empty() && merged == main).then_some(merged)
}

/// A commit on top of `base` with these files, made without a checkout.
fn commit_files(base: &str, files: &[(PathBuf, String)], message: &str) -> Result<String> {
    let root = Path::new(".");
    let index = std::env::temp_dir().join(format!("kepler-baselines-{}", std::process::id()));
    let with_index = |args: &[&str]| {
        let mut git = command("git", args);
        git.env("GIT_INDEX_FILE", &index);
        let out = git.output().map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {}: {}",
                args.join(" "),
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
    };
    let made = (|| {
        with_index(&["read-tree", base])?;
        for (path, text) in files {
            let blob = index.with_extension("blob");
            std::fs::write(&blob, text).map_err(|e| e.to_string())?;
            let id = git(root, &["hash-object", "-w", &blob.display().to_string()])?;
            let _ = std::fs::remove_file(&blob);
            let info = format!("100644,{id},{}", path.display());
            with_index(&["update-index", "--add", "--cacheinfo", &info])?;
        }
        let tree = with_index(&["write-tree"])?;
        git(root, &["commit-tree", &tree, "-p", base, "-m", message])
    })();
    let _ = std::fs::remove_file(&index);
    made
}

/// The most characters GitHub takes in a PR's title.
const TITLE_LIMIT: usize = 256;

/// The title of the train's PR and of its commit.
fn title(prs: &[Pr]) -> String {
    match prs {
        // `Fixes #12` in a title would close that issue. Only descriptions may.
        [pr] if !can_name_issue(&pr.title) => {
            let number = format!(" (#{})", pr.number);
            // GitHub refuses a longer title, and a PR's own title may already be that long.
            let room = TITLE_LIMIT - number.chars().count();
            let mut title: String = pr.title.chars().take(room).collect();
            if title.len() < pr.title.len() {
                title.pop();
                title.push('…');
            }
            title + &number
        }
        _ => {
            let all: Vec<String> = prs.iter().map(|pr| format!("#{}", pr.number)).collect();
            let title = format!("chore(train): merge {}", all.join(", "));
            // The description lists them all.
            if title.chars().count() <= TITLE_LIMIT {
                title
            } else {
                format!("chore(train): merge {} PRs", prs.len())
            }
        }
    }
}

/// Whether GitHub could find an issue in it: `#12`, `GH-12` or a link.
fn can_name_issue(title: &str) -> bool {
    title.contains('#') || title.contains("://") || title.to_lowercase().contains("gh-")
}

/// The PRs and commits that a train's description names, from `describe`.
fn carried(body: &str) -> Vec<(u64, String)> {
    body.lines()
        .filter_map(|line| {
            let (number, head) = line.strip_prefix("- #")?.split_once(" at ")?;
            Some((number.parse().ok()?, head.to_owned()))
        })
        .collect()
}

/// The description of the train's PR and of its commit. GitHub closes the issues that it names, so
/// it has no text from the PRs. GitHub shows their titles in the list by itself.
fn describe(prs: &[Pr]) -> String {
    let mut body = "The gates passed with these together:\n\n".to_owned();
    for pr in prs {
        // `land` of a later train finds them here, if it couldn't mark them as landed.
        body += &format!("- #{} at {}\n", pr.number, pr.head);
    }
    for issue in prs.iter().flat_map(|pr| &pr.closes) {
        body += &format!("\nCloses #{issue}");
    }
    body
}

fn delete_branch(branch: &str) {
    // A branch too many does no harm.
    let _ = output("git", &["push", "--quiet", "origin", "--delete", branch]);
}

struct Merged {
    commit: String,
    /// Whether `main` is now what passed the gates.
    tested: bool,
}

/// Merges the train's PR. Returns nothing if `main` moved before.
///
/// The train never pushes to `main`. GitHub compares the PR's commit when it merges, not `main`. So
/// `main` can still move in the seconds after our check, if the owner merges something. The setting
/// in docs/architecture.md closes that gap. Without it, we can only notice.
fn merge_pr(
    repo: &Repo,
    url: &str,
    base: &str,
    commit: &str,
    [subject, body]: [&str; 2],
) -> Result<Option<Merged>> {
    let merge = [
        "pr",
        "merge",
        url,
        "--squash",
        "--match-head-commit",
        commit,
        // Without these, GitHub takes the messages of all commits, and `Fixes #12` in one closes it.
        "--subject",
        subject,
        "--body",
        body,
    ];
    // Nothing goes between this check and the merge.
    if fetch_main()? != base {
        return Ok(None);
    }
    let merged = output("gh", &merge);
    // Without an answer, it counts as untested.
    let pr = repo.train_pr(url).unwrap_or_default();
    if let Err(why) = merged
        && pr["state"] != "MERGED"
    {
        return if fetch_main()? == base {
            Err(why)
        } else {
            Ok(None)
        };
    }
    fetch_main()?;
    let tree = |c: &str| output("git", &["rev-parse", &format!("{c}^{{tree}}")]);
    let tested = tree(commit)?;
    let merged = text(&pr["mergeCommit"]["oid"]);
    Ok(Some(Merged {
        tested: tree(&merged).is_ok_and(|tree| tree == tested),
        commit: merged,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u64, needs: &[u64]) -> Pr {
        Pr {
            number,
            title: String::new(),
            head: format!("h{number}"),
            needs: needs.to_vec(),
            closes: vec![],
            own_gates: false,
            unreviewed: false,
        }
    }

    fn numbers(prs: &[Pr]) -> Vec<u64> {
        prs.iter().map(|pr| pr.number).collect()
    }

    fn green(files: &[&str]) -> Facts {
        Facts {
            gate: Some("success".into()),
            pushed: Some("2026-01-02T00:00:00Z".into()),
            reviewed: true,
            record: Record::Review,
            files: files.iter().map(|&f| f.into()).collect(),
            title: "chore: a".into(),
            ..Facts::default()
        }
    }

    #[test]
    fn new_dependencies_renew_the_cache() {
        let files = |names: &[&str]| names.iter().map(|&n| n.to_owned()).collect::<Vec<_>>();
        assert!(changes_cache(&files(&["a.rs", "Cargo.lock"])));
        assert!(!changes_cache(&files(&["a.rs", "Cargo.toml"])));
        let action = include_str!("../../.github/actions/setup/action.yml");
        assert!(action.contains("hashFiles('rust-toolchain.toml', 'Cargo.lock')"));
    }

    /// An event with the group of the trains that starts none would drop a waiting train.
    #[test]
    fn only_events_that_start_a_train_share_its_group() {
        let workflow = include_str!("../../.github/workflows/train.yml");
        let words = workflow.split_whitespace().collect::<Vec<_>>().join(" ");
        let between = |from: &str, to: &str| {
            let (_, rest) = words.split_once(from).unwrap();
            rest.split_once(to).unwrap().0.to_owned()
        };
        let group = between("group: >- ${{ ( ", " ) && 'train' || format('no-train-");
        assert_eq!(group, between("pick: if: >- ", " runs-on:"));
        assert!(group.contains("workflow_run"));
    }

    #[test]
    fn ci_leaves_the_note_that_the_train_reads() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        let note = format!("::notice title={TESTED}::$GITHUB_SHA $numbers");
        assert!(ci.contains(&note));
    }

    #[test]
    fn baselines_land_only_on_the_tree_that_was_tested() {
        assert_eq!(tested_main("abc", "abc"), Some("abc"));
        assert_eq!(tested_main("abc", "def"), None);
        assert_eq!(tested_main("", ""), None);
    }

    #[test]
    fn a_batch_closes_the_issues_of_its_prs() {
        let issue = |number: u64, owner: &str, name: &str| json!({"number": number, "repository": {"name": name, "owner": {"login": owner}}});
        let linked = json!([
            issue(3, "a", "b"),
            issue(2, "A", "B"),
            issue(9, "c", "d"),
            issue(3, "a", "b")
        ]);
        assert_eq!(closes(&linked, "a/b"), [2, 3]);
        assert!(closes(&Value::Null, "a/b").is_empty());
        let prs = [
            Pr {
                closes: vec![2, 3],
                ..pr(1, &[])
            },
            pr(4, &[]),
        ];
        assert!(describe(&prs).ends_with("- #4 at h4\n\nCloses #2\nCloses #3"));
        assert_eq!(
            carried(&describe(&prs)),
            [(1, "h1".into()), (4, "h4".into())]
        );
    }

    #[test]
    fn a_title_closes_no_issue() {
        let titled = |title: &str| Pr {
            title: title.into(),
            ..pr(1, &[])
        };
        assert_eq!(title(&[titled("Fix the clock")]), "Fix the clock (#1)");
        for name in [
            "Fixes #5",
            "fix a/b#5",
            "Fix GH-5",
            "Fix https://x/issues/5",
        ] {
            assert_eq!(title(&[titled(name)]), "chore(train): merge #1");
            assert!(!describe(&[titled(name)]).contains(name));
        }
        assert_eq!(
            title(&[titled("a"), pr(2, &[])]),
            "chore(train): merge #1, #2"
        );
        let long = "é".repeat(300);
        let cut = title(&[titled(&long)]);
        assert_eq!(cut.chars().count(), TITLE_LIMIT);
        assert!(cut.ends_with("é… (#1)"), "{cut}");
        let exact = "a".repeat(TITLE_LIMIT - 5);
        assert_eq!(title(&[titled(&exact)]), format!("{exact} (#1)"));
    }

    #[test]
    fn a_large_batch_gets_a_short_title() {
        let prs: Vec<Pr> = (100..150).map(|n| pr(n, &[])).collect();
        assert_eq!(title(&prs), "chore(train): merge 50 PRs");
    }

    #[test]
    fn a_status_tells_where_a_pr_landed() {
        let status = |state: &str, why: &str| {
            let statuses =
                json!({"statuses": [{"context": "train", "state": state, "description": why}]});
            landed(&statuses, 1)
        };
        assert_eq!(status("success", &landing(1, "abc")), Some("abc".into()));
        assert_eq!(status("failure", "#1 merged as abc"), None);
        assert_eq!(status("success", "#1 merged"), None);
        // Another PR at the same commit landed, not this one.
        assert_eq!(status("success", "#12 merged as abc"), None);
        assert_eq!(status("success", "merged as abc"), None);
        // Two PRs at one commit: a later status for #2 keeps #1's landing.
        let train = |state: &str, why: &str| json!({"context": "train", "state": state, "description": why});
        let both = json!({"statuses": [
            train("failure", "breaks the gates"), train("success", &landing(2, "def")),
            train("success", &landing(1, "abc")),
        ]});
        assert_eq!(landed(&both, 1), Some("abc".into()));
        assert_eq!(landed(&both, 2), Some("def".into()));
        assert_eq!(landed(&both, 3), None);
        let open = Facts {
            landed: Some("abc".into()),
            ..green(&["a"])
        };
        assert!(matches!(judge(&open), Verdict::Wait(_)));
    }

    #[test]
    fn a_ready_pr_is_green_and_reviewed() {
        let ready = green(&["crates/sim/ecs/src/lib.rs"]);
        assert_eq!(judge(&ready), Verdict::Ready);
        let wait = |facts| assert!(matches!(judge(&facts), Verdict::Wait(_)));
        let refuse = |facts| assert!(matches!(judge(&facts), Verdict::Refuse(_)));
        wait(Facts {
            gate: None,
            ..ready.clone()
        });
        wait(Facts {
            reviewed: false,
            ..ready.clone()
        });
        wait(Facts {
            broke: true,
            ..ready.clone()
        });
        wait(Facts {
            draft: true,
            ..ready.clone()
        });
        refuse(Facts {
            record: Record::Missing,
            ..ready.clone()
        });
        // `Workshop::add` looks at what an excuse is for.
        let excused = Facts {
            record: Record::Excuse,
            ..ready.clone()
        };
        assert_eq!(judge(&excused), Verdict::Ready);
        // Its review isn't done.
        wait(Facts {
            reviewed: false,
            record: Record::Missing,
            ..ready.clone()
        });
        refuse(Facts {
            gate: Some("failure".into()),
            ..ready.clone()
        });
        refuse(Facts {
            gate: Some("cancelled".into()),
            ..ready.clone()
        });
        refuse(Facts {
            fork: true,
            ..ready
        });
    }

    #[test]
    fn who_sets_the_status_can_review() {
        let status =
            |context: &str, who: &str| json!({ "context": context, "creator": { "login": who } });
        let all = [
            status("train", "other"),
            status("review", BOT),
            status("review", "coordinator"),
        ];
        assert_eq!(reviewers(&json!({ "statuses": all })), ["coordinator"]);
        assert_eq!(short(NO_RECORD), NO_RECORD);
    }

    #[test]
    fn a_title_that_says_nothing_is_refused() {
        let mut facts = green(&["crates/sim/ecs/src/lib.rs"]);
        facts.title = "Fix the clock".into();
        assert!(matches!(judge(&facts), Verdict::Refuse(_)));
        facts.title = "fix(ecs): keep the row order".into();
        assert_eq!(judge(&facts), Verdict::Ready);
    }

    #[test]
    fn protected_files_need_a_label_newer_than_the_commits() {
        for file in [
            "gates/golden/hashes.json",
            ".github/CODEOWNERS",
            "xtask/src/train.rs",
            "crates/sim/clippy.toml",
            "crates/sim/ecs/clippy.toml",
            "crates/sim/ecs/.clippy.toml",
            ".cargo/config.toml",
            "rust-toolchain",
            "crates/present/render/golden/a.png",
        ] {
            let facts = green(&["a.rs", file]);
            assert!(matches!(judge(&facts), Verdict::Refuse(_)), "{file}");
            let label = |at: &str| Facts {
                label_added: Some(at.into()),
                ..facts.clone()
            };
            assert_eq!(judge(&label("2026-01-02T00:00:01Z")), Verdict::Ready);
            for early in ["2026-01-01T23:59:59Z", "2026-01-02T00:00:00Z"] {
                assert!(matches!(judge(&label(early)), Verdict::Refuse(_)));
            }
            let unknown = Facts {
                pushed: None,
                ..label("2026-01-02T00:00:01Z")
            };
            assert!(matches!(judge(&unknown), Verdict::Wait(_)));
        }
        assert!(!is_protected("docs/gates/a.md"));
        assert!(!is_protected("crates/sim/ecs/src/golden.rs"));
    }

    #[test]
    fn the_push_is_the_last_change_of_the_branch() {
        let change = |after: &str, at: &str| json!({ "after": after, "timestamp": at });
        let changes = json!([change("b", "2"), change("a", "1")]);
        assert_eq!(pushed(&changes, "b"), Some("2".into()));
        // The branch moved on since we listed the PR.
        assert_eq!(pushed(&changes, "a"), None);
        assert_eq!(pushed(&json!([]), "a"), None);
    }

    #[test]
    fn only_the_owners_label_counts() {
        let event = |id: u64, event: &str, who: &str, label: &str| {
            json!({ "id": id, "event": event, "actor": { "login": who },
                "label": { "name": label }, "created_at": id.to_string() })
        };
        let added = |events: &[Value]| label_added(&events.iter().collect::<Vec<_>>(), "owner");
        let mut events = vec![
            event(1, "labeled", "owner", LABEL),
            event(2, "unlabeled", "owner", LABEL),
            event(3, "labeled", "owner", LABEL),
            event(4, "labeled", "agent", "bug"),
        ];
        assert_eq!(added(&events), Some("3".into()));
        // The owner took it away and somebody else put it back.
        events.push(event(5, "unlabeled", "owner", LABEL));
        events.push(event(6, "labeled", "agent", LABEL));
        assert_eq!(added(&events), None);
    }

    #[test]
    fn the_newest_check_and_status_count() {
        let check = |id: u64, conclusion: Value| json!({ "id": id, "conclusion": conclusion });
        let newest = |checks: Value| conclusion(&json!({ "check_runs": checks }));
        let (old, new) = (check(1, json!("success")), check(2, json!("failure")));
        assert_eq!(newest(json!([old, new])), Some("failure".into()));
        assert_eq!(newest(json!([new, old])), Some("failure".into()));
        assert_eq!(newest(json!([old, check(2, Value::Null)])), None);
        assert_eq!(newest(json!([])), None);

        let status = |context: &str, state: &str| json!({ "context": context, "state": state });
        let answer = json!({ "statuses": [
            status("train", "success"), status("review", "failure"), status("review", "success"),
        ] });
        let review = latest_status(&answer, "review").unwrap();
        assert_eq!(review["state"], "failure");
        assert!(latest_status(&answer, "gate").is_none());
    }

    #[test]
    fn what_needs_a_skipped_pr_waits_too() {
        let chain = vec![
            pr(1, &[]),
            pr(2, &[1]),
            pr(3, &[2]),
            pr(4, &[]),
            pr(5, &[9]),
        ];
        // 9 is on `main`.
        let merge = |pr: &Pr| Ok((pr.number == 1).then(|| "it conflicts".to_owned()));
        let (merged, refused) = merge_all(chain, &[1, 2], merge).unwrap();
        assert_eq!(numbers(&merged), [4, 5]);
        assert_eq!(refused, [(pr(1, &[]), "it conflicts".to_owned())]);
    }

    #[test]
    fn reads_dependencies() {
        let body = "Adds x.\n\nDepends on #12 and https://github.com/a/b/pull/7.\n- depends on #9\nSee #3.";
        assert_eq!(needs(body), [7, 9, 12]);
        assert!(needs("It depends on #4.").is_empty());
    }

    #[test]
    fn reads_only_the_first_sentence_of_dependencies() {
        assert_eq!(needs("Depends on #257. Part of #235."), [257]);
        assert_eq!(needs("Depends on #12, #13. See #3."), [12, 13]);
        assert_eq!(needs("Depends on #12 and #13; closes #4"), [12, 13]);
        assert_eq!(needs("Depends on #12, part of #3"), [12]);
        assert_eq!(needs("Depends on #12 (fixes #3)"), [12]);
        assert_eq!(needs("Depends on https://github.com/a/b/pull/12."), [12]);
        assert_eq!(needs("Depends on #12.\nDepends on #14"), [12, 14]);
        assert_eq!(
            needs("Depends on https://github.com/a/bugfixes/pull/12"),
            [12]
        );
        assert_eq!(
            needs("Depends on https://github.com/a/fixes/pull/12."),
            [12]
        );
        assert_eq!(needs("Depends on #12,closes #3"), [12]);
    }

    #[test]
    fn a_needed_issue_says_so() {
        assert_eq!(
            blocked_why(&pr(2, &[235, 257]), &[235]),
            "#235 is an issue, not a PR"
        );
        assert_eq!(
            blocked_why(&pr(2, &[257]), &[235]),
            "it needs another PR first"
        );
    }

    #[test]
    fn orders_by_need_then_number() {
        let (ordered, blocked) = order(
            vec![
                pr(1, &[3]),
                pr(2, &[]),
                pr(3, &[99]),
                pr(4, &[5]),
                pr(6, &[6]),
            ],
            &[1, 2, 3, 4, 5, 6],
        );
        assert_eq!(numbers(&ordered), [2, 3, 1]);
        assert_eq!(numbers(&blocked), [4, 6]);
    }

    #[test]
    fn finds_the_pr_that_breaks_a_batch() {
        for count in 1..=9 {
            for bad in 0..count {
                let mut runs = 0;
                let found = culprit(count, |first| {
                    runs += 1;
                    Ok(first <= bad)
                });
                assert_eq!(found, Ok(bad));
                assert!(runs <= 5, "{runs} runs for {bad} of {count}");
            }
        }
    }

    #[test]
    fn a_red_main_blames_no_pr() {
        assert!(culprit(1, |_| Ok(false)).is_err());
        assert!(culprit(5, |_| Ok(false)).is_err());
    }

    /// Runs trains until one lands. Returns what landed and what was refused, in order.
    fn trains(main: &[u64], mut ready: Vec<u64>, green: fn(&[u64]) -> bool) -> [Vec<u64>; 2] {
        let mut refused = vec![];
        let passes = |prs: &[u64]| green(&[main, prs].concat());
        while !passes(&ready) {
            let at = culprit(ready.len(), |count| Ok(passes(&ready[..count]))).unwrap();
            refused.push(ready.remove(at));
        }
        [ready, refused]
    }

    #[test]
    fn a_pr_refused_too_early_lands_on_its_next_try() {
        // 1 and 2 only work together with 3. 4 never works.
        let green = |prs: &[u64]| {
            let has = |n| prs.contains(&n);
            !has(4) && (!(has(1) && has(2)) || has(3))
        };
        let [landed, refused] = trains(&[], vec![1, 2, 3, 4], green);
        assert_eq!((&landed[..], &refused[..]), (&[1, 3][..], &[2, 4][..]));
        assert_eq!(trains(&landed, refused, green), [vec![2], vec![4]]);
    }

    #[test]
    fn a_new_review_gives_another_try() {
        let status = |id: u64, context: &str, why: &str| json!({ "id": id, "context": context, "description": why });
        let broke = |statuses: [Value; 2]| broke(&json!({ "statuses": statuses }));
        assert!(broke([status(2, "train", BREAKS), status(1, "review", "")]));
        assert!(!broke([
            status(3, "review", ""),
            status(2, "train", BREAKS)
        ]));
        // The train checks the other reasons each time.
        assert!(!broke([
            status(2, "train", "it conflicts"),
            status(1, "review", "")
        ]));
    }

    #[test]
    fn only_a_pr_of_the_batch_can_be_blamed() {
        let batch = json!({ "prs": [{ "number": 12, "head": "a" }, { "number": 3, "head": "b" }] });
        assert_eq!(blamed(&batch, "3").unwrap()["head"], "b");
        for other in ["", "1", "null", "12 3"] {
            assert!(blamed(&batch, other).is_none(), "{other}");
        }
    }

    /// A repository with a batch of three PRs. Each adds a file with its number.
    struct Fixture {
        root: PathBuf,
        batch: Value,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let root = std::env::temp_dir().join(format!("kepler-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).unwrap();
            let run = |args: &[&str]| git(&root, args).unwrap();
            run(&["init", "--quiet"]);
            run(&["config", "commit.gpgsign", "false"]);
            run(&["commit", "--quiet", "--allow-empty", "-m", "main"]);
            let base = run(&["rev-parse", "HEAD"]);
            let mut prs = vec![];
            for number in 1..=3 {
                run(&["checkout", "--quiet", "--detach", &base]);
                std::fs::write(root.join(number.to_string()), "").unwrap();
                run(&["add", "."]);
                run(&["commit", "--quiet", "-m", "a PR"]);
                prs.push(Pr {
                    head: run(&["rev-parse", "HEAD"]),
                    ..pr(number, &[])
                });
            }
            run(&["checkout", "--quiet", "--detach", &base]);
            let shop = Workshop::new((root.clone(), root.join("target")), &base).unwrap();
            for pr in &prs {
                assert!(shop.merge(pr).unwrap());
            }
            let commit = shop.git(&["rev-parse", "HEAD"]).unwrap();
            run(&["update-ref", REF, &commit]);
            let prs: Vec<Value> = prs
                .iter()
                .map(|pr| json!({ "number": pr.number }))
                .collect();
            let batch = json!({ "base": base, "commit": commit, "prs": prs });
            Self { root, batch }
        }

        fn shop(&self) -> Workshop {
            let place = (self.root.clone(), self.root.join("target"));
            Workshop::new(place, &text(&self.batch["commit"])).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn tests_the_commits_of_the_batch() {
        let fixture = Fixture::new("examine");
        let shop = fixture.shop();
        let seen = std::cell::RefCell::new(vec![]);
        let blame = |bad: &str| {
            seen.borrow_mut().clear();
            examine(&fixture.batch, &shop, |shop, _| {
                let has = |n: &&str| shop.folder.join(n).exists();
                seen.borrow_mut().push(
                    ["1", "2", "3"]
                        .iter()
                        .copied()
                        .filter(has)
                        .collect::<String>(),
                );
                Ok(!has(&bad))
            })
            .unwrap()
        };
        assert_eq!(blame("none"), None);
        assert_eq!(*seen.borrow(), ["123"]);
        assert_eq!(blame("3"), Some(3));
        assert_eq!(blame("2"), Some(2));
        assert_eq!(blame("1"), Some(1));
        assert_eq!(*seen.borrow(), ["123", "1", ""]);
    }

    #[test]
    fn only_a_batch_with_a_labelled_pr_runs_its_own_gates() {
        let mut fixture = Fixture::new("own-gates");
        fixture.batch["prs"][1]["brings_gates"] = json!(true);
        let shop = fixture.shop();
        let seen = std::cell::RefCell::new(vec![]);
        let at = examine(&fixture.batch, &shop, |shop, own| {
            let count = (1..=3).filter(|n| shop.folder.join(n.to_string()).exists());
            seen.borrow_mut().push((count.count(), own));
            Ok(false)
        });
        assert!(at.unwrap_err().contains("`main` itself"));
        assert_eq!(*seen.borrow(), [(3, true), (1, false), (0, false)]);

        let with = |label: Option<&str>, file: &str| Facts {
            label_added: label.map(str::to_owned),
            ..green(&[file])
        };
        let late = Some("2026-01-03T00:00:00Z");
        assert!(has_own_gates(&with(late, "xtask/src/rules.rs")));
        assert!(!has_own_gates(&with(None, "xtask/src/rules.rs")));
        assert!(!has_own_gates(&with(late, "gates/budgets.json")));
    }

    #[test]
    fn a_refusal_that_is_no_longer_true_is_not_posted() {
        let was = json!({ "number": 1, "head": "a", "title": "chore: a", "unreviewed": false,
            "is_ready": false, "why": "old" });
        let open = |facts: Facts| {
            let pr = Pr {
                title: "chore: a".into(),
                head: "a".into(),
                ..pr(1, &[])
            };
            (pr, facts)
        };
        let still = |was: &Value, facts: Facts| still_refused(was, Some(&open(facts)), false);
        let label = |at: &str| Facts {
            label_added: Some(at.into()),
            ..green(&["xtask/a.rs"])
        };
        // The label came, or it is too old.
        assert_eq!(still(&was, label("2026-01-03T00:00:00Z")), None);
        let old = still(&was, label("2026-01-01T00:00:00Z")).unwrap();
        assert!(old.contains("new commits after the label"), "{old}");
        // The gate runs again, passed or failed since.
        let gate = |gate: Option<&str>| Facts {
            gate: gate.map(str::to_owned),
            ..green(&[])
        };
        assert_eq!(still(&was, gate(None)), None);
        assert_eq!(still(&was, gate(Some("success"))), None);
        assert!(still(&was, gate(Some("failure"))).is_some());
        // The review came, or its status went away.
        let review = |reviewed, record| Facts {
            reviewed,
            record,
            ..green(&[])
        };
        assert_eq!(still(&was, review(true, Record::Review)), None);
        assert_eq!(still(&was, review(false, Record::Missing)), None);
        let none = still(&was, review(true, Record::Missing));
        assert_eq!(none.as_deref(), Some(NO_RECORD));
        // Closed, or with another commit.
        assert_eq!(still_refused(&was, None, false), None);
        let mut moved = was.clone();
        moved["head"] = json!("b");
        assert_eq!(still(&moved, gate(Some("failure"))), None);

        // What the batch said about a ready PR holds as long as nothing changed.
        let mut conflict = was;
        conflict["is_ready"] = json!(true);
        assert_eq!(still(&conflict, green(&[])), Some("old".into()));
        assert_eq!(
            still_refused(&conflict, Some(&open(green(&[]))), true),
            None
        );
        conflict["title"] = json!("fix: a");
        assert_eq!(still(&conflict, green(&[])), None);
    }

    #[test]
    fn two_prs_cannot_share_a_change_file() {
        let fixture = Fixture::new("shared");
        let (root, shop) = (&fixture.root, fixture.shop());
        let base = text(&fixture.batch["base"]);
        let fix = |number: u64, from: &str, note: Option<(&str, &str)>| {
            git(root, &["checkout", "--quiet", "--detach", from]).unwrap();
            std::fs::create_dir_all(root.join("crates")).unwrap();
            std::fs::write(root.join(format!("crates/{number}")), "").unwrap();
            if let Some((name, text)) = note {
                std::fs::create_dir_all(root.join(changes::FOLDER)).unwrap();
                std::fs::write(root.join(changes::FOLDER).join(name), text).unwrap();
            }
            git(root, &["add", "crates", changes::FOLDER]).unwrap();
            git(root, &["commit", "--quiet", "-m", "a fix"]).unwrap();
            Pr {
                title: "fix: a".into(),
                head: git(root, &["rev-parse", "HEAD"]).unwrap(),
                ..pr(number, &[])
            }
        };
        let first = fix(4, &base, Some(("fix.md", "the same")));
        assert_eq!(shop.add(&first), Ok(None));
        let batch = shop.git(&["rev-parse", "HEAD"]).unwrap();
        let twin = fix(5, &base, Some(("fix.md", "the same")));
        // Its branch holds the first one's file.
        let stacked = fix(6, &first.head, None);
        // New on `main` like the first one's file, but it says nothing else.
        let copied = fix(7, &first.head, Some(("copy.md", "the same")));
        for pr in [twin, stacked, copied] {
            let why = shop.add(&pr).unwrap().unwrap();
            assert!(why.contains("change file"), "{why}");
            assert_eq!(shop.git(&["rev-parse", "HEAD"]).unwrap(), batch);
        }
        let own = fix(8, &first.head, Some(("own.md", "its own")));
        assert_eq!(shop.add(&own), Ok(None));
    }

    #[test]
    fn a_replaced_bundle_lands_nothing() {
        let fixture = Fixture::new("bundle");
        let root = &fixture.root;
        let base = text(&fixture.batch["base"]);
        let commit = text(&fixture.batch["commit"]);
        let bundle = root.join("batch.bundle").display().to_string();
        pack(root, &bundle, &base).unwrap();
        assert_eq!(unpack(root, &bundle, &commit), Ok(()));
        // The same PRs in a real history, but not what was picked and tested.
        git(root, &["update-ref", REF, &format!("{commit}~1")]).unwrap();
        pack(root, &bundle, &base).unwrap();
        assert!(unpack(root, &bundle, &commit).is_err());
    }
}
