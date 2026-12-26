//! The merge train. It merges PRs into `main` that are green and reviewed, tested together.
//!
//! It runs as two jobs. The first has a token that can only read, because it runs code from PRs:
//! it builds the batch on top of `main`, runs the gates, and drops the PRs that break them. The
//! second can write but runs no code from a PR: it checks the batch again and merges it.
//!
//! Both use `main`'s copy of this program, so a PR can't change the rules that judge it.
//!
//! A PR is ready when its last commit has
//! - a successful check `gate`, from CI, and
//! - a successful commit status `review`, which the coordinator sets after a clean review.
//!
//! The train leaves a commit status `train` on the PRs that it refuses, with the reason.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::{
    Result,
    run::{command, output, read, show_command},
};

const LABEL: &str = "gate-change";
/// The app that runs GitHub Actions. Another app or person can't fake a check of it.
const ACTIONS: u64 = 15368;

/// Changes here can weaken the gates, so they need the owner's label.
fn is_protected(path: &str) -> bool {
    let folders = ["gates/", ".github/", "xtask/", ".cargo/"];
    let files = ["crates/sim/clippy.toml", "rust-toolchain.toml"];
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
    /// When the owner added the label, if the PR has it.
    label_added: Option<String>,
    /// When the last commit was pushed to the branch, if the PR has the label.
    pushed: Option<String>,
    files: Vec<String>,
}

fn judge(facts: &Facts) -> Verdict {
    if facts.fork {
        return Verdict::Refuse("it comes from a fork".into());
    }
    if facts.draft {
        return Verdict::Wait("it's a draft".into());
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
        Some("success") if facts.reviewed => Verdict::Ready,
        Some("success") => Verdict::Wait("it has no clean review".into()),
        Some(_) => Verdict::Refuse("the check `gate` failed".into()),
    }
}

/// Finds `Depends on #12` and `Depends on https://github.com/a/b/pull/12`.
fn needs(body: &str) -> Vec<u64> {
    let mut found = vec![];
    for line in body.lines() {
        let line = line.trim_start_matches(['-', '*', ' ']).to_lowercase();
        let Some(rest) = line.strip_prefix("depends on") else {
            continue;
        };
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

/// Merges PRs in this order. Returns those that merged and those that conflict. What needs a PR
/// that didn't merge waits, and so does what needs that one.
fn merge_all(
    prs: Vec<Pr>,
    missing: &[u64],
    mut merge: impl FnMut(&Pr) -> Result<bool>,
) -> Result<(Vec<Pr>, Vec<Pr>)> {
    let (mut merged, mut conflicting) = (vec![], vec![]);
    for pr in prs {
        if !can_follow(&pr, &merged, missing) {
            println!("#{}: waits, it needs a PR that didn't merge", pr.number);
        } else if merge(&pr)? {
            merged.push(pr);
        } else {
            conflicting.push(pr);
        }
    }
    Ok((merged, conflicting))
}

/// Finds the largest batch that passes. `passes` tells whether `main` plus these PRs is green.
/// Returns the batch and the PRs that broke it.
fn settle(
    mut prs: Vec<Pr>,
    mut passes: impl FnMut(&[Pr]) -> Result<bool>,
) -> Result<(Vec<Pr>, Vec<Pr>)> {
    let mut bad = vec![];
    let mut main_is_green = false;
    while !prs.is_empty() && !passes(&prs)? {
        if !main_is_green {
            if !passes(&[])? {
                return Err("`main` itself fails the gates".into());
            }
            main_is_green = true;
        }
        // The first `good` PRs pass, the first `red` fail.
        let (mut good, mut red) = (0, prs.len());
        while red - good > 1 {
            let middle = usize::midpoint(good, red);
            if passes(&prs[..middle])? {
                good = middle;
            } else {
                red = middle;
            }
        }
        let culprit = prs.remove(good);
        let mut gone = vec![culprit.number];
        bad.push(culprit);
        // What needs it can't merge either. They get their turn when it's fixed.
        while let Some(at) = prs
            .iter()
            .position(|p| p.needs.iter().any(|n| gone.contains(n)))
        {
            gone.push(prs.remove(at).number);
        }
    }
    Ok((prs, bad))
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

/// The conclusion of the newest check. Opening a PR again starts a second one for the same commit.
fn conclusion(checks: &Value) -> Option<String> {
    let newest = list(&checks["check_runs"])
        .iter()
        .max_by_key(|check| check["id"].as_u64())?;
    newest["conclusion"].as_str().map(str::to_owned)
}

/// The status that counts for a context. GitHub gives the newest first, and `commits/<sha>/status`
/// gives only the newest.
fn latest_status<'a>(answer: &'a Value, context: &str) -> Option<&'a Value> {
    list(&answer["statuses"])
        .iter()
        .find(|status| status["context"] == context)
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

/// When the branch got the commit that it points at. A commit's own date can be anything.
fn pushed(activity: &Value, head: &str) -> Option<String> {
    let newest = list(activity).first()?;
    (newest["after"] == head).then(|| text(&newest["timestamp"]))
}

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
        let fields = "number,title,body,headRefOid,headRefName,isDraft,isCrossRepository,labels";
        let all = gh(&[
            "pr", "list", "--repo", &self.name, "--base", "main", "--state", "open", "--limit",
            "200", "--json", fields,
        ])?;
        let mut prs = vec![];
        for value in list(&all) {
            // The train's own.
            if text(&value["headRefName"]).starts_with("train/") {
                continue;
            }
            let pr = Pr {
                number: value["number"].as_u64().ok_or("a PR without a number")?,
                title: text(&value["title"]),
                head: text(&value["headRefOid"]),
                needs: needs(&text(&value["body"])),
            };
            let facts = self.facts(&pr, value)?;
            prs.push((pr, facts));
        }
        Ok(prs)
    }

    fn facts(&self, pr: &Pr, value: &Value) -> Result<Facts> {
        let checks = self.api(&format!(
            "commits/{}/check-runs?check_name=gate&app_id={ACTIONS}&per_page=100",
            pr.head
        ))?;
        let statuses = self.statuses(&pr.head)?;
        let review = latest_status(&statuses, "review");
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
        Ok(Facts {
            draft: value["isDraft"] == true,
            fork: value["isCrossRepository"] == true,
            gate: conclusion(&checks),
            reviewed: review.is_some_and(|s| s["state"] == "success"),
            label_added,
            pushed,
            files: changed_files(pr)?,
        })
    }

    fn statuses(&self, head: &str) -> Result<Value> {
        self.api(&format!("commits/{head}/status?per_page=100"))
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

    fn is_on_main(&self, number: u64) -> bool {
        // An issue or a wrong number isn't on `main` either. Whoever wrote it can correct it.
        let Ok(pr) = self.api(&format!("pulls/{number}")) else {
            return false;
        };
        let is_ancestor = |commit: &Value| {
            let commit = text(commit);
            let args = ["merge-base", "--is-ancestor", &commit, "origin/main"];
            output("git", &args).is_ok()
        };
        // A squash leaves the head out of `main`.
        pr["merged"] == true
            && (is_ancestor(&pr["head"]["sha"]) || is_ancestor(&pr["merge_commit_sha"]))
    }

    fn set_status(&self, head: &str, context: &str, state: &str, why: &str) -> Result {
        let short: String = why.chars().take(140).collect();
        let same = |s: &Value| s["state"] == state && s["description"] == short.as_str();
        if latest_status(&self.statuses(head)?, context).is_some_and(same) {
            return Ok(());
        }
        let path = format!("repos/{}/statuses/{head}", self.name);
        let fields = [
            format!("state={state}"),
            format!("context={context}"),
            format!("description={short}"),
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

/// Fetches the PR and lists what it changes. A renamed file counts as two.
fn changed_files(pr: &Pr) -> Result<Vec<String>> {
    fetch(pr)?;
    let range = format!("origin/main...{}", pr.head);
    let list = output(
        "git",
        &["diff", "--name-only", "--no-renames", "-z", &range],
    )?;
    Ok(list
        .split('\0')
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect())
}

fn fetch(pr: &Pr) -> Result {
    output("git", &["fetch", "--quiet", "origin", &pr.head]).map(|_| ())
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

/// A checkout of its own, where the train puts a batch together.
struct Workshop {
    folder: PathBuf,
    base: String,
    target: PathBuf,
}

impl Workshop {
    fn new(base: &str) -> Result<Self> {
        let root = std::env::current_dir().map_err(|e| e.to_string())?;
        let target = std::env::var_os("CARGO_TARGET_DIR").map_or(root.join("target"), Into::into);
        let folder = target.join("train");
        let path = folder.display().to_string();
        let _ = output("git", &["worktree", "remove", "--force", &path]);
        output(
            "git",
            &["worktree", "add", "--detach", "--quiet", &path, base],
        )?;
        Ok(Self {
            folder,
            base: base.into(),
            target,
        })
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let folder = self.folder.display().to_string();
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
            // Code from a PR runs here.
            .env_remove("GH_TOKEN")
            .env_remove("GITHUB_TOKEN")
    }

    fn reset(&self) -> Result {
        self.git(&["reset", "--hard", "--quiet", &self.base])?;
        self.git(&["clean", "-fdq"]).map(|_| ())
    }

    /// Runs the gates of this program on what is in the folder.
    fn gate(&self) -> Result<bool> {
        let program = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut gate = command(&program.display().to_string(), &["gate"]);
        match show_command(self.inside(&mut gate)) {
            Ok(()) => Ok(true),
            Err(e) => {
                println!("{e}");
                Ok(false)
            }
        }
    }
}

impl Drop for Workshop {
    fn drop(&mut self) {
        let path = self.folder.display().to_string();
        let _ = output("git", &["worktree", "remove", "--force", &path]);
    }
}

struct Batch {
    base: String,
    commit: String,
    prs: Vec<Pr>,
    refused: Vec<(Pr, String)>,
}

fn assemble(repo: &Repo) -> Result<Batch> {
    let base = fetch_main()?;
    let (mut ready, mut refused) = (vec![], vec![]);
    for (pr, facts) in repo.open_prs()? {
        match judge(&facts) {
            Verdict::Ready => {
                println!("#{}: ready", pr.number);
                ready.push(pr);
            }
            Verdict::Wait(why) => println!("#{}: waits, {why}", pr.number),
            Verdict::Refuse(why) => {
                println!("#{}: refused, {why}", pr.number);
                refused.push((pr, why));
            }
        }
    }
    let missing = repo.missing(&ready);
    let (ready, blocked) = order(ready, &missing);
    for pr in blocked {
        println!("#{}: waits, it needs another PR first", pr.number);
    }
    let mut batch = Batch {
        commit: base.clone(),
        base,
        prs: vec![],
        refused,
    };
    if ready.is_empty() {
        return Ok(batch);
    }

    let shop = Workshop::new(&batch.base)?;
    // First drop what conflicts, so that the gates run on a batch that exists.
    let (merged, conflicting) = merge_all(ready, &missing, |pr| shop.merge(pr))?;
    for pr in conflicting {
        println!("#{}: refused, it conflicts", pr.number);
        batch
            .refused
            .push((pr, "it conflicts with `main` or the batch".into()));
    }
    let (prs, bad) = settle(merged, |prs| {
        shop.reset()?;
        for pr in prs {
            if !shop.merge(pr)? {
                // Without a PR that was dropped, another one can conflict.
                return Ok(false);
            }
        }
        let numbers: Vec<String> = prs.iter().map(|pr| format!("#{}", pr.number)).collect();
        println!("\n== testing main {}", numbers.join(" "));
        shop.gate()
    })?;
    for pr in bad {
        println!("#{}: refused, it breaks the batch", pr.number);
        batch
            .refused
            .push((pr, "the gates fail with it on top of `main`".into()));
    }
    if !prs.is_empty() {
        batch.commit = shop.git(&["rev-parse", "HEAD"])?;
        // Keeps the commit after the folder is gone.
        output("git", &["update-ref", REF, &batch.commit])?;
    }
    batch.prs = prs;
    Ok(batch)
}

const REF: &str = "refs/train/batch";

pub fn dry_run() -> Result {
    let batch = assemble(&Repo::new()?)?;
    let numbers: Vec<String> = batch
        .prs
        .iter()
        .map(|pr| format!("#{}", pr.number))
        .collect();
    if numbers.is_empty() {
        println!("dry run: nothing to merge");
    } else {
        println!("dry run: would merge {}", numbers.join(", "));
    }
    Ok(())
}

pub fn test(file: &str) -> Result {
    let batch = assemble(&Repo::new()?)?;
    let pr = |pr: &Pr| json!({ "number": pr.number, "head": pr.head });
    let refused = batch.refused.iter().map(|(refused, why)| {
        let mut value = pr(refused);
        value["why"] = json!(why);
        value
    });
    let value = json!({
        "base": batch.base,
        "commit": batch.commit,
        "prs": batch.prs.iter().map(pr).collect::<Vec<_>>(),
        "refused": refused.collect::<Vec<_>>(),
    });
    std::fs::write(file, value.to_string()).map_err(|e| format!("{file}: {e}"))?;
    if !batch.prs.is_empty() {
        let range = format!("{}..{REF}", batch.base);
        output(
            "git",
            &["bundle", "create", "--quiet", &bundle(file), &range],
        )?;
    }
    Ok(())
}

fn bundle(file: &str) -> String {
    format!("{file}.bundle")
}

pub fn land(file: &str) -> Result {
    let batch: Value = serde_json::from_str(&read(file)?).map_err(|e| e.to_string())?;
    let repo = Repo::new()?;
    for refused in list(&batch["refused"]) {
        let (head, why) = (text(&refused["head"]), text(&refused["why"]));
        repo.set_status(&head, "train", "failure", &why)?;
    }
    let wanted = list(&batch["prs"]);
    if wanted.is_empty() {
        println!("nothing to merge");
        return Ok(());
    }
    let (base, commit) = (text(&batch["base"]), text(&batch["commit"]));
    if fetch_main()? != base {
        println!("`main` moved. The next train tests these PRs again");
        return Ok(());
    }

    // The first job ran code from the PRs, so check what it gives us.
    let open = repo.open_prs()?;
    let mut prs = vec![];
    for value in wanted {
        let found = open
            .iter()
            .find(|(pr, _)| value["number"] == pr.number && value["head"] == pr.head.as_str());
        match found {
            Some((pr, facts)) if judge(facts) == Verdict::Ready => prs.push(pr.clone()),
            _ => {
                println!(
                    "#{} changed. The next train takes the others",
                    value["number"]
                );
                return Ok(());
            }
        }
    }
    let missing = repo.missing(&prs);
    if let Some(at) = (0..prs.len()).find(|&at| !can_follow(&prs[at], &prs[..at], &missing)) {
        println!("#{} needs a PR that isn't before it", prs[at].number);
        return Ok(());
    }
    let spec = format!("+{REF}:{REF}");
    let file = Path::new(file).display().to_string();
    output("git", &["fetch", "--quiet", &bundle(&file), &spec])?;
    check_history(&base, &commit, &prs)?;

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
    repo.set_status(&commit, "gate", "success", "passed in the merge train")?;
    let numbers: Vec<String> = prs.iter().map(|pr| format!("#{}", pr.number)).collect();
    let body = prs
        .iter()
        .map(|pr| format!("- #{} {}\n", pr.number, pr.title));
    let body = format!(
        "The gates passed with these together:\n\n{}",
        body.collect::<String>()
    );
    let title = format!("Merge train: {}", numbers.join(", "));
    let url = output(
        "gh",
        &[
            "pr", "create", "--repo", &repo.name, "--base", "main", "--head", &branch, "--title",
            &title, "--body", &body,
        ],
    )?;
    let merge = [
        "pr",
        "merge",
        &url,
        "--merge",
        "--match-head-commit",
        &commit,
        "--delete-branch",
    ];
    output("gh", &merge)?;
    let main = fetch_main()?;
    let tree = |c: &str| output("git", &["rev-parse", &format!("{c}^{{tree}}")]);
    if tree(&main)? != tree(&commit)? {
        return Err(format!(
            "{url} merged, but `main` isn't what the train tested"
        ));
    }
    for pr in &prs {
        repo.set_status(&pr.head, "train", "success", "merged")?;
    }
    println!("merged {} with {url}", numbers.join(", "));
    Ok(())
}

/// The batch is `main` plus one merge commit per PR, and each holds what git makes of that merge.
/// Only the lockfile may differ, because the train generates it.
fn check_history(base: &str, commit: &str, prs: &[Pr]) -> Result {
    let mut at = commit.to_owned();
    for pr in prs.iter().rev() {
        let parents = output("git", &["show", "--no-patch", "--format=%P", &at])?;
        let (first, second) = parents
            .split_once(' ')
            .ok_or("the batch isn't made of merges")?;
        if second != pr.head {
            return Err(format!(
                "the batch doesn't hold #{} as it is now",
                pr.number
            ));
        }
        let merge = command(
            "git",
            &["merge-tree", "--write-tree", "--name-only", first, second],
        )
        .output()
        .map_err(|e| e.to_string())?;
        let printed = String::from_utf8_lossy(&merge.stdout).into_owned();
        let tree = printed.lines().next().ok_or("git can't merge this again")?;
        let differs = output("git", &["diff", "--name-only", "--no-renames", tree, &at])?;
        if !(differs.is_empty() || differs == "Cargo.lock") {
            return Err(format!(
                "the batch changes more than #{}: {differs}",
                pr.number
            ));
        }
        at = first.to_owned();
    }
    if at == base {
        Ok(())
    } else {
        Err("the batch doesn't start at `main`".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u64, needs: &[u64]) -> Pr {
        Pr {
            number,
            title: String::new(),
            head: String::new(),
            needs: needs.to_vec(),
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
            files: files.iter().map(|&f| f.into()).collect(),
            ..Facts::default()
        }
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
            draft: true,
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
    fn protected_files_need_a_label_newer_than_the_commits() {
        for file in [
            "gates/golden/hashes.json",
            ".github/CODEOWNERS",
            "xtask/src/train.rs",
            "crates/sim/clippy.toml",
            "crates/sim/ecs/clippy.toml",
            "crates/sim/ecs/.clippy.toml",
            ".cargo/config.toml",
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
        let (merged, conflicting) = merge_all(chain, &[1, 2], |pr| Ok(pr.number != 1)).unwrap();
        assert_eq!(numbers(&merged), [4, 5]);
        assert_eq!(numbers(&conflicting), [1]);
    }

    #[test]
    fn reads_dependencies() {
        let body = "Adds x.\n\nDepends on #12 and https://github.com/a/b/pull/7.\n- depends on #9\nSee #3.";
        assert_eq!(needs(body), [7, 9, 12]);
        assert!(needs("It depends on #4.").is_empty());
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
    fn finds_the_prs_that_break_a_batch() {
        let batch = || {
            vec![
                pr(1, &[]),
                pr(2, &[]),
                pr(3, &[]),
                pr(4, &[2]),
                pr(5, &[]),
                pr(6, &[]),
            ]
        };
        for bad in [
            vec![],
            vec![1],
            vec![2],
            vec![6],
            vec![1, 6],
            vec![2, 5],
            vec![1, 2, 3, 5, 6],
        ] {
            let mut runs = 0;
            let (good, dropped) = settle(batch(), |prs| {
                runs += 1;
                Ok(!prs.iter().any(|pr| bad.contains(&pr.number)))
            })
            .unwrap();
            assert_eq!(numbers(&dropped), bad);
            let rest: Vec<u64> = (1..=6)
                .filter(|n| !bad.contains(n) && !(*n == 4 && bad.contains(&2)))
                .collect();
            assert_eq!(numbers(&good), rest);
            assert!(runs <= 1 + 5 * bad.len(), "{runs} runs for {bad:?}");
        }
    }

    #[test]
    fn two_prs_that_only_break_together() {
        let (good, dropped) = settle(vec![pr(1, &[]), pr(2, &[]), pr(3, &[])], |prs| {
            Ok(!(prs.iter().any(|p| p.number == 1) && prs.iter().any(|p| p.number == 3)))
        })
        .unwrap();
        assert_eq!((numbers(&good), numbers(&dropped)), (vec![1, 2], vec![3]));
    }

    #[test]
    fn a_red_main_blames_no_pr() {
        assert!(settle(vec![pr(1, &[])], |_| Ok(false)).is_err());
    }
}
