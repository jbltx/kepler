//! Merges `main` into the branch of a PR, and pushes the result.
//!
//! PRs that add a crate or a dependency all change `Cargo.lock`, so each merge makes the others
//! conflict. This settles only what has one right answer:
//! - `Cargo.lock` is made again: the versions of `main`, plus what the branch needs.
//! - In the `Cargo.toml` of the root, lines that both sides add at the same place are all kept.
//!
//! - A file that a squashed PR changed, when the branch holds that PR's last head and `main` still
//!   has the file as that head left it: the branch's side is right, because it went on from there.
//!
//! Anything else is for a person or an agent, so it stops and names the files.
//!
//! A merge that git settles can still not build, such as a match arm that the other side made
//! unreachable. So each merge must pass the quick checks before anything is pushed: rustfmt, and
//! Clippy of the crates that the merge changed and of those that directly use them. Coverage
//! waits for CI, which measures it on the pushed head: on a slow machine it took half an hour,
//! and `main` moved on meanwhile. `--coverage` runs it before the push anyway.
//! `cargo xtask pipeline sync` skips all checks: it runs in CI, which checks the pushed head.
//!
//! A PR can need others that are still open: a stack. Then each branch gets the one below it, from
//! the bottom up. All branches are pushed at once, or none. It never force-pushes, so if somebody
//! pushed in the meantime, git refuses.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use serde_json::Value;

use crate::{
    Result,
    run::{bytes_in, command, output, show_command},
};

const MAIN: &str = "refs/remotes/origin/main";
const LOCK: &str = "Cargo.lock";
const MANIFEST: &str = "Cargo.toml";

/// An open PR.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Open {
    number: u64,
    branch: String,
    /// The branch that it merges into.
    base: String,
    /// PRs that must merge first.
    needs: Vec<u64>,
    fork: bool,
}

/// A PR that merged into `main` as one new commit.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Squashed {
    number: u64,
    /// The last commit of its branch.
    head: String,
    /// Its commit on `main`.
    merged: String,
}

/// One branch to update, and the branches that go into it before `main`.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    branch: String,
    /// Its PR, unless it has none yet.
    pr: Option<u64>,
    below: Vec<String>,
}

/// How `update` left the PR or branch it was asked about.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Every branch had all it needs already.
    Current {
        /// The PRs of the branches, those below in a stack first.
        prs: Vec<u64>,
    },
    /// Merged without a conflict, and pushed if the mode says so.
    Merged {
        /// The PRs of the branches, those below in a stack first.
        prs: Vec<u64>,
    },
    /// A conflict that needs a person or an agent. Nothing was pushed.
    Conflict {
        /// The PR whose branch conflicts. In a stack, one below the PR asked about can.
        pr: Option<u64>,
        /// The PRs below it that merged cleanly first, those below in a stack first. A conflict
        /// they had before is settled.
        settled: Vec<u64>,
        /// What to tell them.
        why: String,
        /// The files left to merge by hand.
        files: Vec<String>,
    },
}

/// What `update` does after a clean merge.
#[derive(Clone, Copy, Debug)]
pub struct Mode {
    /// rustfmt and Clippy before the push. CI checks the new head anyway, but on the merge of
    /// somebody's checkout a red gate after the push would only cost time.
    pub checks: bool,
    pub push: bool,
}

/// `target` is the number of a PR, or a branch on GitHub. With `coverage`, the merge's tests and
/// coverage run before the push too.
pub fn run(target: &str, coverage: bool) -> Result {
    let mode = Mode {
        checks: true,
        push: true,
    };
    match update_with(target, mode, coverage)? {
        Outcome::Conflict { why, .. } => Err(why),
        Outcome::Current { .. } | Outcome::Merged { .. } => Ok(()),
    }
}

/// Merges `main` into the branch of `target`, and those below it in a stack.
pub fn update(target: &str, mode: Mode) -> Result<Outcome> {
    update_with(target, mode, false)
}

fn update_with(target: &str, mode: Mode, with_coverage: bool) -> Result<Outcome> {
    let steps = steps(&open_prs()?, target)?;
    let place = |branch: &str| format!("refs/remotes/origin/{branch}");
    let mut fetch: Vec<String> = NO_MAINTENANCE.iter().map(|&arg| arg.to_owned()).collect();
    fetch.extend(["fetch".to_owned(), "--quiet".into(), "origin".into()]);
    fetch.push(format!("+refs/heads/main:{MAIN}"));
    for step in &steps {
        let branch = &step.branch;
        fetch.push(format!("+refs/heads/{branch}:{}", place(branch)));
    }
    output("git", &fetch.iter().map(String::as_str).collect::<Vec<_>>())?;

    let shop = Shop::new()?;
    let squashed = squashed()?;
    let mut done: Vec<(&str, String)> = vec![];
    let mut settled = vec![];
    let mut push = vec![];
    for step in &steps {
        let branch = &step.branch;
        let before = output("git", &["rev-parse", &place(branch)])?;
        shop.git(&["reset", "--hard", "--quiet", &before])?;
        // Only those that it went on from. A head that isn't here can't be in it.
        let held: Vec<Squashed> = squashed
            .iter()
            .filter(|pr| {
                shop.git(&["merge-base", "--is-ancestor", &pr.head, &before])
                    .is_ok()
            })
            .cloned()
            .collect();
        let below = step.below.iter().map(|name| {
            let made = done.iter().find(|(branch, _)| branch == name);
            made.map(|(_, commit)| (name.as_str(), commit.as_str()))
        });
        for (name, commit) in below.flatten().chain([("main", MAIN)]) {
            if let Err(why) = shop.merge(name, commit, branch, &held) {
                return match shop.conflict.take() {
                    Some(files) => Ok(Outcome::Conflict {
                        pr: step.pr,
                        settled,
                        why,
                        files,
                    }),
                    None => Err(why),
                };
            }
        }
        shop.refuse_markers(branch)?;
        let after = shop.git(&["rev-parse", "HEAD"])?;
        if after == before {
            println!("{branch}: has everything already");
        } else {
            println!("{branch}: {} -> {}", &before[..10], &after[..10]);
            if mode.checks {
                println!("{branch}: checking it with rustfmt and Clippy");
                format(&shop.folder, branch)?;
                let changed = shop.git(&["diff", "--name-only", &before, &after])?;
                let lint = to_lint(changed.lines(), &packages(&shop.folder)?);
                clippy(&shop.folder, &shop.target, branch, &lint)?;
            }
            if with_coverage {
                println!("{branch}: running its tests with coverage");
                coverage(&shop.folder, &shop.target, branch)?;
            }
            push.push(format!("{after}:refs/heads/{branch}"));
        }
        done.push((branch, after));
        settled.extend(step.pr);
    }
    // A conflict that a stack had below is settled too: `sync` takes its label away.
    let prs = steps.iter().filter_map(|step| step.pr).collect();
    if push.is_empty() {
        return Ok(Outcome::Current { prs });
    }
    if !mode.push {
        println!("merged, but not pushed");
        return Ok(Outcome::Merged { prs });
    }
    let mut args = vec!["push", "--quiet", "--atomic", "origin"];
    args.extend(push.iter().map(String::as_str));
    output("git", &args)?;
    println!(
        "pushed. The new commits need the status `review` again. Pull before you work on in another \
         checkout"
    );
    Ok(Outcome::Merged { prs })
}

/// The PRs that merged into `main` last. Those from long ago have no branch left on top of them.
fn squashed() -> Result<Vec<Squashed>> {
    let args = [
        "pr",
        "list",
        "--state",
        "merged",
        "--base",
        "main",
        "--limit",
        "100",
        "--json",
        "number,headRefOid,mergeCommit",
    ];
    let all: Value = serde_json::from_str(&output("gh", &args)?).map_err(|e| e.to_string())?;
    let all = all.as_array().ok_or("gh gave no list of PRs")?;
    Ok(all
        .iter()
        .filter_map(|pr| {
            Some(Squashed {
                number: pr["number"].as_u64()?,
                head: pr["headRefOid"].as_str()?.to_owned(),
                merged: pr["mergeCommit"]["oid"].as_str()?.to_owned(),
            })
        })
        .collect())
}

fn open_prs() -> Result<Vec<Open>> {
    let fields = "number,headRefName,baseRefName,body,isCrossRepository";
    let args = [
        "pr", "list", "--state", "open", "--limit", "200", "--json", fields,
    ];
    let all: Value = serde_json::from_str(&output("gh", &args)?).map_err(|e| e.to_string())?;
    let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
    let all = all.as_array().ok_or("gh gave no list of PRs")?;
    all.iter()
        .map(|pr| {
            Ok(Open {
                number: pr["number"].as_u64().ok_or("a PR without a number")?,
                branch: text(&pr["headRefName"]),
                base: text(&pr["baseRefName"]),
                needs: needs(&text(&pr["body"])),
                fork: pr["isCrossRepository"] == true,
            })
        })
        .collect()
}

/// Finds `Depends on #12` and `Depends on https://github.com/a/b/pull/12`.
pub fn needs(body: &str) -> Vec<u64> {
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

/// The branches to update for this PR or branch, each after those that it needs.
fn steps(open: &[Open], target: &str) -> Result<Vec<Step>> {
    let number = target.trim_start_matches('#').parse::<u64>().ok();
    let found = open.iter().find(|pr| match number {
        Some(number) => pr.number == number,
        None => pr.branch == target && !pr.fork,
    });
    let mut steps = vec![];
    match (found, number) {
        (Some(pr), _) => add(open, pr, &mut vec![], &mut steps)?,
        (None, Some(number)) => return Err(format!("#{number} isn't an open PR")),
        // A branch without a PR yet.
        (None, None) => steps.push(Step {
            branch: target.into(),
            pr: None,
            below: vec![],
        }),
    }
    if steps.iter().any(|step| step.branch == "main") {
        return Err("`main` only changes through a PR".into());
    }
    Ok(steps)
}

/// Adds the steps for a PR. `above` are the PRs on the way here.
fn add(open: &[Open], pr: &Open, above: &mut Vec<u64>, steps: &mut Vec<Step>) -> Result {
    if above.contains(&pr.number) {
        return Err(format!("#{} needs itself", pr.number));
    }
    if steps.iter().any(|step| step.branch == pr.branch) {
        return Ok(());
    }
    if pr.fork {
        return Err(format!("#{} comes from a fork", pr.number));
    }
    // What it needs and isn't open is on `main`, or not our business.
    let below: Vec<&Open> = open
        .iter()
        .filter(|other| {
            pr.needs.contains(&other.number) || (!other.fork && other.branch == pr.base)
        })
        .collect();
    if pr.base != "main" && !below.iter().any(|other| other.branch == pr.base) {
        return Err(format!(
            "#{} merges into {}, which has no open PR",
            pr.number, pr.base
        ));
    }
    above.push(pr.number);
    for other in &below {
        add(open, other, above, steps)?;
    }
    above.pop();
    steps.push(Step {
        branch: pr.branch.clone(),
        pr: Some(pr.number),
        below: below.iter().map(|other| other.branch.clone()).collect(),
    });
    Ok(())
}

/// For each git that may start maintenance in the background, such as `fetch`, `merge` and
/// `commit`. Maintenance can prune a checkout that `git worktree add` has begun but not yet
/// locked, and then that add fails.
const NO_MAINTENANCE: [&str; 4] = ["-c", "maintenance.auto=false", "-c", "gc.auto=0"];

/// A checkout of its own, so that no other one changes.
struct Shop {
    folder: PathBuf,
    /// Where Clippy builds, shared with the checkout around it so that it builds less.
    target: PathBuf,
    /// The files that the last merge left in conflict, when it stopped for that.
    conflict: std::cell::RefCell<Option<Vec<String>>>,
}

impl Shop {
    fn new() -> Result<Self> {
        let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
        let root = std::env::current_dir().map_err(|e| e.to_string())?;
        // Two runs at once don't share it.
        let name = format!("update-{}", std::process::id());
        let target = root.join(target);
        let folder = target.join(name);
        let path = folder.display().to_string();
        output(
            "git",
            &["worktree", "add", "--detach", "--quiet", &path, MAIN],
        )?;
        Ok(Self {
            folder,
            target,
            conflict: Default::default(),
        })
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let args = [&NO_MAINTENANCE[..], args].concat();
        let bytes = bytes_in(&self.folder, "git", &args)?;
        Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
    }

    /// Merges a commit into `branch`, which is checked out here. `name` is what it is called.
    /// `held` are the squashed PRs whose last head `branch` holds.
    fn merge(&self, name: &str, commit: &str, branch: &str, held: &[Squashed]) -> Result {
        let message = format!("chore: merge {name} into {branch}");
        // A recorded resolution could be wrong here, and nobody would see it.
        let args = [
            "-c",
            "rerere.enabled=false",
            "merge",
            "--quiet",
            "-m",
            &message,
            commit,
        ];
        let Err(why) = self.git(&args) else {
            return Ok(());
        };
        let list = self.git(&["diff", "--name-only", "--diff-filter=U", "-z"])?;
        let mut files: Vec<&str> = list.split('\0').filter(|f| !f.is_empty()).collect();
        if files.is_empty() {
            return Err(why);
        }
        // Any manifest can change what the lock file needs.
        let manifests = files.iter().any(|file| file.ends_with(MANIFEST));
        let lock = files.contains(&LOCK);
        files.retain(|file| *file != LOCK);
        // What both sides had already. A squash in there can settle nothing: main changed on after it.
        let base = self.git(&["merge-base", "HEAD", commit])?;
        let held: Vec<&Squashed> = held
            .iter()
            .filter(|pr| {
                self.git(&["merge-base", "--is-ancestor", &pr.merged, &base])
                    .is_err()
            })
            .collect();
        let mut left = vec![];
        for file in files {
            match self.went_on_from(commit, file, &held)? {
                Some(pr) => {
                    self.take_branch_side(commit, file, &pr.head)?;
                    let number = pr.number;
                    println!("{branch}: keeps its side of {file}, which went on from #{number}");
                }
                None => left.push(file),
            }
        }
        if left.contains(&MANIFEST) && self.keep_additions()? {
            left.retain(|file| *file != MANIFEST);
            self.git(&["add", MANIFEST])?;
        }
        if !left.is_empty() {
            let files = left.iter().map(|file| (*file).to_owned()).collect();
            self.conflict.replace(Some(files));
            return Err(format!(
                "{branch} conflicts with {name}. Merge it by hand, nothing was pushed:\n  {}",
                left.join("\n  ")
            ));
        }
        if manifests || lock {
            // From the commit that comes in: what is on `main` was tested.
            self.git(&["checkout", commit, "--", LOCK])?;
            bytes_in(&self.folder, "cargo", &["update", "--workspace", "--quiet"]).map_err(
                |why| format!("{branch}: can't make {LOCK} again, nothing was pushed\n{why}"),
            )?;
            self.git(&["add", LOCK])?;
        }
        self.git(&["commit", "--quiet", "-m", &message]).map(|_| ())
    }

    /// The squashed PR that `file` went on from, on the branch, if `commit` still has it as that
    /// PR's last head left it. Then the branch has all that `commit` has in it, and more.
    /// `held` must not be in the merge base yet.
    ///
    /// Several can fit, with the same content but another mode. The latest is the one whose head
    /// holds all the others, and its mode is the one the branch went on from. Without such a
    /// one it is a conflict: an earlier head could bring back a bit that the branch removed.
    fn went_on_from<'a>(
        &self,
        commit: &str,
        file: &str,
        held: &[&'a Squashed],
    ) -> Result<Option<&'a Squashed>> {
        // Nothing if there is no such file.
        let blob = |at: &str| {
            self.git(&["rev-parse", "--verify", "--quiet", &format!("{at}:{file}")])
                .ok()
        };
        let incoming = blob(commit);
        let mut fit: Vec<&'a Squashed> = vec![];
        for pr in held {
            let parent = format!("{}^", pr.merged);
            let changed = self.git(&["diff", "--name-only", "-z", &parent, &pr.merged])?;
            if changed.split('\0').any(|name| name == file) && blob(&pr.head) == incoming {
                fit.push(pr);
            }
        }
        let holds = |pr: &Squashed, other: &Squashed| {
            other.head == pr.head
                || self
                    .git(&["merge-base", "--is-ancestor", &other.head, &pr.head])
                    .is_ok()
        };
        Ok(fit
            .iter()
            .find(|pr| fit.iter().all(|other| holds(pr, other)))
            .copied())
    }

    /// Settles a conflict with the side of the branch, which is checked out: the file, or none.
    /// `head` is the last head of the squashed PR that the branch went on from. The content is the
    /// branch's, but a mode that `commit` changed since `head` stays: `main` can have made the
    /// file executable after the squash.
    fn take_branch_side(&self, commit: &str, file: &str, head: &str) -> Result {
        let Some(ours) = self.mode("HEAD", file)? else {
            self.git(&["rm", "--quiet", "--force", "--", file])?;
            return Ok(());
        };
        self.git(&["checkout", "HEAD", "--", file])?;
        // Git puts a link or a submodule that takes the place of a file under a path of its own,
        // so here only the executable bit can differ.
        let theirs = self.mode(commit, file)?;
        if theirs != self.mode(head, file)?
            && let Some(theirs) = theirs
            && theirs != ours
        {
            let flag = if theirs == "100755" { "+x" } else { "-x" };
            self.git(&["update-index", &format!("--chmod={flag}"), "--", file])?;
            // So that the file on disk has the mode too.
            self.git(&["checkout-index", "--force", "--", file])?;
        }
        Ok(())
    }

    /// The mode of `file` at `commit`, such as `100755`, or nothing if there is no such file.
    fn mode(&self, commit: &str, file: &str) -> Result<Option<String>> {
        let entry = self.git(&["ls-tree", "-z", commit, "--", file])?;
        Ok(entry.split_once(' ').map(|(mode, _)| mode.to_owned()))
    }

    /// Settles the root's manifest if both sides only added lines. Returns whether it could.
    fn keep_additions(&self) -> Result<bool> {
        // Shows the lines of the common ancestor too. Fails if one side deleted the file.
        if self
            .git(&["checkout", "--conflict=diff3", "--", MANIFEST])
            .is_err()
        {
            return Ok(false);
        }
        let file = self.folder.join(MANIFEST);
        let Some(text) = both(&crate::run::read(&file)?) else {
            return Ok(false);
        };
        std::fs::write(&file, text).map_err(|e| format!("{MANIFEST}: {e}"))?;
        Ok(true)
    }

    /// Somebody can have committed a conflict before.
    fn refuse_markers(&self, branch: &str) -> Result {
        let pattern = r"^(<{7}|[|]{7}|>{7})( |$)";
        let args = ["grep", "-lIE", pattern, "HEAD"];
        let out = command("git", &args)
            .current_dir(&self.folder)
            .output()
            .map_err(|e| format!("can't run git: {e}"))?;
        match out.status.code() {
            // Nothing found.
            Some(1) => Ok(()),
            Some(0) => Err(format!(
                "{branch} has conflict markers, nothing was pushed:\n{}",
                String::from_utf8_lossy(&out.stdout).trim_end()
            )),
            _ => Err(String::from_utf8_lossy(&out.stderr).into_owned()),
        }
    }
}

impl Drop for Shop {
    fn drop(&mut self) {
        let path = self.folder.display().to_string();
        let _ = output("git", &["worktree", "remove", "--force", &path]);
    }
}

/// A crate of the workspace.
#[derive(Debug)]
struct Package {
    name: String,
    /// From the root of the workspace.
    folder: PathBuf,
    /// The crates of the workspace that it depends on.
    uses: Vec<String>,
}

/// The crates of the workspace in a checkout.
fn packages(folder: &Path) -> Result<Vec<Package>> {
    let args = ["metadata", "--no-deps", "--format-version", "1", "--locked"];
    let text = String::from_utf8_lossy(&bytes_in(folder, "cargo", &args)?).into_owned();
    let value: Value = serde_json::from_str(&text).map_err(|e| format!("cargo metadata: {e}"))?;
    let root = Path::new(
        value["workspace_root"]
            .as_str()
            .ok_or("no workspace root")?,
    );
    let all = value["packages"].as_array().ok_or("no packages")?;
    let names: BTreeSet<&str> = all.iter().filter_map(|p| p["name"].as_str()).collect();
    all.iter()
        .map(|package| {
            let manifest = Path::new(package["manifest_path"].as_str().ok_or("no manifest")?);
            let folder = manifest.parent().ok_or("no folder")?;
            let uses = package["dependencies"].as_array().map_or(vec![], |deps| {
                let deps = deps.iter().filter_map(|dep| dep["name"].as_str());
                deps.filter(|name| names.contains(name))
                    .map(str::to_owned)
                    .collect()
            });
            Ok(Package {
                name: package["name"].as_str().ok_or("no name")?.to_owned(),
                folder: folder.strip_prefix(root).unwrap_or(folder).to_owned(),
                uses,
            })
        })
        .collect()
}

/// What Clippy checks after a merge.
#[derive(Debug, PartialEq, Eq)]
enum Lint {
    /// A change that reaches every crate, such as one of `Cargo.lock` or a `clippy.toml`.
    Workspace,
    /// The crates that hold a changed file, and those that directly use them. None if the merge
    /// changed no crate.
    Packages(BTreeSet<String>),
}

/// The crates that `changed`, the files that the merge changed, can break.
fn to_lint<'a>(changed: impl Iterator<Item = &'a str>, packages: &[Package]) -> Lint {
    let mut hit = BTreeSet::new();
    for file in changed {
        let path = Path::new(file);
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if name == "clippy.toml" || name == ".clippy.toml" || name == LOCK {
            return Lint::Workspace;
        }
        let holder = packages
            .iter()
            .filter(|package| path.starts_with(&package.folder))
            .max_by_key(|package| package.folder.components().count());
        match holder {
            Some(package) => {
                hit.insert(package.name.clone());
            }
            // The root manifest, `.cargo/` or `rust-toolchain.toml`.
            None if name.ends_with(".toml") || path.starts_with(".cargo") => {
                return Lint::Workspace;
            }
            None => {}
        }
    }
    let users = packages
        .iter()
        .filter(|package| package.uses.iter().any(|name| hit.contains(name)))
        .map(|package| package.name.clone());
    let users: Vec<String> = users.collect();
    hit.extend(users);
    Lint::Packages(hit)
}

/// Runs rustfmt on a checkout as CI does.
fn format(folder: &Path, branch: &str) -> Result {
    let out = command("cargo", &["fmt", "--all", "--check"])
        .current_dir(folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let files: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("Diff in"))
        .collect();
    Err(format!(
        "{branch} fails rustfmt after the merge, nothing was pushed:\n  {}",
        files.join("\n  ")
    ))
}

/// Runs Clippy on a checkout as CI does, and names the errors if it fails.
fn clippy(folder: &Path, target: &Path, branch: &str, lint: &Lint) -> Result {
    let target = target.display().to_string();
    let mut args = vec!["clippy"];
    match lint {
        Lint::Workspace => args.push("--workspace"),
        Lint::Packages(names) if names.is_empty() => {
            println!("{branch}: the merge changed no crate, no Clippy");
            return Ok(());
        }
        Lint::Packages(names) => {
            for name in names {
                args.extend(["--package", name]);
            }
        }
    }
    args.extend([
        "--all-targets",
        "--locked",
        "--quiet",
        "--message-format=short",
        "--target-dir",
        &target,
        "--",
        "-D",
        "warnings",
    ]);
    let out = command("cargo", &args)
        .current_dir(folder)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("can't run cargo: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr);
    let errors: Vec<&str> = text.lines().filter(|line| line.contains("error")).collect();
    let errors = if errors.is_empty() {
        text.trim_end().to_owned()
    } else {
        errors.join("\n  ")
    };
    Err(format!(
        "{branch} fails Clippy after the merge, nothing was pushed:\n  {errors}"
    ))
}

/// Runs the merge's own `cargo xtask coverage --like-ci`, in the build folder of Clippy.
fn coverage_command(folder: &Path, target: &Path) -> Command {
    let mut cargo = command("cargo", &["xtask", "coverage", "--like-ci"]);
    cargo
        .current_dir(folder)
        .env("CARGO_TARGET_DIR", target)
        .stdin(Stdio::null());
    cargo
}

/// Its tests pass, and line coverage holds, as CI measures it.
fn coverage(folder: &Path, target: &Path, branch: &str) -> Result {
    show_command(&mut coverage_command(folder, target)).map_err(|why| {
        format!("{why}\n{branch} fails the tests or coverage after the merge, nothing was pushed")
    })
}

/// The text of a manifest with conflicts, in git's style `diff3`, with the lines of both sides.
/// Nothing if a side did more than add lines that stand on their own.
fn both(text: &str) -> Option<String> {
    let mut settled = String::new();
    let mut lines = text.split_inclusive('\n');
    while let Some(line) = lines.next() {
        if !line.starts_with("<<<<<<< ") {
            settled += line;
            continue;
        }
        let mut until = |mark: &str| -> Option<Vec<&str>> {
            let mut part = vec![];
            loop {
                let line = lines.next()?;
                if line.trim_end() == mark || line.starts_with(&format!("{mark} ")) {
                    return Some(part);
                }
                part.push(line);
            }
        };
        let (ours, before, theirs) = (until("|||||||")?, until("=======")?, until(">>>>>>>")?);
        if !before.is_empty() {
            return None;
        }
        settled.extend(ours.iter().copied());
        if ours == theirs {
            continue;
        }
        if !ours.iter().chain(&theirs).all(|line| stands_alone(line)) {
            return None;
        }
        for line in theirs {
            if ours.contains(&line) {
                continue;
            }
            // The same entry with two values.
            if key(line).is_some_and(|k| ours.iter().any(|our| key(our) == Some(k))) {
                return None;
            }
            settled += line;
        }
    }
    Some(settled)
}

/// Whether a line means the same wherever it is in its table or list. A `[table]` changes what the
/// lines after it mean, and a value can go on in the next line.
fn stands_alone(line: &str) -> bool {
    let line = line.trim();
    let count = |marks: [char; 2]| line.matches(marks).count();
    let is_entry = line.contains(" = ") || (line.starts_with('"') && line.ends_with(','));
    line.is_empty()
        || line.starts_with('#')
        || (is_entry
            && !line.starts_with('[')
            && !line.contains("\"\"\"")
            && !line.contains("'''")
            && count(['[', '{']) == count([']', '}']))
}

/// What a line gives a value to.
fn key(line: &str) -> Option<&str> {
    let line = line.trim();
    let (key, _) = line.split_once(" = ")?;
    (!line.starts_with('#')).then_some(key.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(number: u64, base: &str, needs: &[u64]) -> Open {
        Open {
            number,
            branch: format!("b{number}"),
            base: base.into(),
            needs: needs.into(),
            fork: false,
        }
    }

    #[test]
    fn a_stack_goes_from_the_bottom_up() {
        // #9 is on `main` already.
        let open = [
            pr(1, "main", &[2, 3]),
            pr(2, "main", &[3, 9]),
            pr(3, "main", &[]),
            pr(4, "b1", &[]),
            pr(5, "main", &[]),
        ];
        let names = |target: &str| -> Vec<String> {
            let steps = steps(&open, target).unwrap();
            steps
                .iter()
                .map(|step| format!("{} < {}", step.branch, step.below.join(" ")))
                .collect()
        };
        // Each step knows its PR, so that a conflict below names the PR that has it.
        let prs = |target: &str| -> Vec<Option<u64>> {
            steps(&open, target)
                .unwrap()
                .iter()
                .map(|step| step.pr)
                .collect()
        };
        assert_eq!(prs("4"), [Some(3), Some(2), Some(1), Some(4)]);
        assert_eq!(prs("without-a-pr"), [None]);
        assert_eq!(names("4"), ["b3 < ", "b2 < b3", "b1 < b2 b3", "b4 < b1"]);
        assert_eq!(names("#5"), ["b5 < "]);
        assert_eq!(names("b2"), ["b3 < ", "b2 < b3"]);
        assert_eq!(names("without-a-pr"), ["without-a-pr < "]);
    }

    #[test]
    fn refuses_what_it_can_not_push() {
        let fork = Open {
            fork: true,
            ..pr(4, "main", &[])
        };
        let open = [
            pr(1, "main", &[2]),
            pr(2, "main", &[1]),
            pr(3, "gone", &[]),
            fork,
            pr(5, "main", &[4]),
        ];
        for (target, why) in [
            ("1", "needs itself"),
            ("3", "no open PR"),
            ("4", "a fork"),
            ("5", "a fork"),
            ("6", "isn't an open PR"),
            ("main", "only changes through a PR"),
        ] {
            let error = steps(&open, target).unwrap_err();
            assert!(error.contains(why), "{target}: {error}");
        }
    }

    fn package(name: &str, folder: &str, uses: &[&str]) -> Package {
        Package {
            name: name.into(),
            folder: folder.into(),
            uses: uses.iter().map(|&name| name.to_owned()).collect(),
        }
    }

    /// Clippy of the whole workspace took most of the time of an update.
    #[test]
    fn lints_the_crates_that_the_merge_changed_and_their_users() {
        let packages = [
            package("ecs", "crates/sim/ecs", &[]),
            package("ecs-derive", "crates/sim/ecs/derive", &[]),
            package("physics", "crates/sim/physics", &["ecs"]),
            package("game", "crates/game", &["physics"]),
            package("xtask", "xtask", &[]),
        ];
        let lint = |files: &[&str]| to_lint(files.iter().copied(), &packages);
        let names = |names: &[&str]| Lint::Packages(names.iter().map(|&n| n.into()).collect());
        // A crate inside another is its own.
        assert_eq!(
            lint(&["crates/sim/ecs/derive/src/lib.rs"]),
            names(&["ecs-derive"])
        );
        // Direct users, not those further away.
        assert_eq!(
            lint(&["crates/sim/ecs/src/world.rs", "docs/a.md"]),
            names(&["ecs", "physics"])
        );
        assert_eq!(lint(&["docs/a.md", "README.md"]), names(&[]));
        // A crate named like the start of another's folder isn't in it.
        assert_eq!(lint(&["crates/gameplay/notes.md"]), names(&[]));
        for file in [
            "Cargo.lock",
            "Cargo.toml",
            "clippy.toml",
            "crates/game/clippy.toml",
            ".cargo/config.toml",
            "rust-toolchain.toml",
        ] {
            assert_eq!(lint(&[file]), Lint::Workspace, "{file}");
        }
    }

    /// A merge that drops coverage would push a red CI run.
    #[test]
    fn measures_coverage_as_ci_does_in_the_merge() {
        let cargo = coverage_command(Path::new("/w/update-1"), Path::new("/t"));
        let args: Vec<_> = cargo.get_args().collect();
        assert_eq!(args, ["xtask", "coverage", "--like-ci"]);
        assert_eq!(cargo.get_current_dir(), Some(Path::new("/w/update-1")));
        let target = cargo
            .get_envs()
            .find(|(name, _)| *name == "CARGO_TARGET_DIR");
        assert_eq!(
            target,
            Some(("CARGO_TARGET_DIR".as_ref(), Some("/t".as_ref())))
        );
    }

    #[test]
    fn reads_dependencies() {
        let body = "Adds x.\n\nDepends on #12 and https://github.com/a/b/pull/7.\n- depends on #9\nSee #3.";
        assert_eq!(needs(body), [7, 9, 12]);
        assert!(needs("It depends on #4.").is_empty());
    }

    /// A repository where PR #7 changed `a`, a branch went on from its last head, and #7 squashed.
    /// Returns it, with the branch checked out, and #7.
    /// `name` must not start with `update-`: the tests in `tests/update.rs` use those folders, and
    /// the gate runs both at once.
    fn after_a_squash(name: &str) -> (Shop, Squashed) {
        let folder = crate::run::target().unwrap().join("tmp").join(name);
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let shop = Shop {
            folder: folder.clone(),
            target: folder.clone(),
            conflict: Default::default(),
        };
        let git = |args: &[&str]| shop.git(args).unwrap();
        let commit_as = |file: &str, text: &str, message: &str| {
            std::fs::write(folder.join(file), text).unwrap();
            git(&["add", file]);
            git(&["commit", "--quiet", "-m", message]);
            git(&["rev-parse", "HEAD"])
        };
        let commit = |file: &str, text: &str| commit_as(file, text, file);
        git(&["init", "--quiet", "-b", "main"]);
        git(&["config", "user.name", "a"]);
        git(&["config", "user.email", "a@example.com"]);
        commit("a", "1\n2\n3\n");
        commit("b", "1\n");
        git(&["switch", "--quiet", "-c", "pr"]);
        let head = commit("a", "1\ntwo\n3\n");
        git(&["switch", "--quiet", "-c", "branch"]);
        commit("a", "1\nTWO\n3\n");
        git(&["switch", "--quiet", "main"]);
        // Its own message, or in the same second it would be the same commit as `head`.
        let merged = commit_as("a", "1\ntwo\n3\n", "a (#7)");
        commit("b", "one\n");
        git(&["switch", "--quiet", "branch"]);
        let pr = Squashed {
            number: 7,
            head,
            merged,
        };
        (shop, pr)
    }

    #[test]
    fn keeps_the_side_of_a_branch_that_went_on_from_a_squashed_pr() {
        let (shop, pr) = after_a_squash("shop-squashed");
        shop.merge("main", "main", "branch", &[pr]).unwrap();
        let read = |file: &str| crate::run::read(shop.folder.join(file)).unwrap();
        assert_eq!(read("a"), "1\nTWO\n3\n");
        assert_eq!(read("b"), "one\n");
        assert_eq!(shop.git(&["status", "--porcelain"]).unwrap(), "");
        std::mem::forget(shop);
    }

    #[test]
    fn a_squashed_pr_settles_nothing_that_main_changed_since() {
        let (shop, pr) = after_a_squash("shop-changed-since");
        shop.git(&["switch", "--quiet", "main"]).unwrap();
        std::fs::write(shop.folder.join("a"), "1\ndeux\n3\n").unwrap();
        shop.git(&["commit", "--quiet", "-am", "a"]).unwrap();
        shop.git(&["switch", "--quiet", "branch"]).unwrap();
        let error = shop
            .merge("main", "main", "branch", std::slice::from_ref(&pr))
            .unwrap_err();
        assert!(error.contains("conflicts with main"), "{error}");
        assert_eq!(shop.conflict.take(), Some(vec!["a".to_owned()]));
        shop.git(&["merge", "--abort"]).unwrap();
        // Nor does a PR that the branch didn't go on from.
        let error = shop.merge("main", "main", "branch", &[]).unwrap_err();
        assert!(error.contains("conflicts with main"), "{error}");
        std::mem::forget(shop);
    }

    #[test]
    fn a_squash_that_both_sides_have_settles_nothing() {
        let (shop, pr) = after_a_squash("shop-squash-in-base");
        let git = |args: &[&str]| shop.git(args).unwrap();
        let write = |text: &str| std::fs::write(shop.folder.join("a"), text).unwrap();
        git(&["switch", "--quiet", "main"]);
        write("1\nzwei\n3\n");
        git(&["commit", "--quiet", "-am", "a"]);
        git(&["switch", "--quiet", "branch"]);
        git(&["merge", "--quiet", "-s", "ours", "-m", "m", "main"]);
        // Main goes back to what #7 left: a real change, which the branch must not drop.
        git(&["switch", "--quiet", "main"]);
        write("1\ntwo\n3\n");
        git(&["commit", "--quiet", "-am", "a"]);
        git(&["switch", "--quiet", "branch"]);
        let error = shop.merge("main", "main", "branch", &[pr]).unwrap_err();
        assert!(error.contains("conflicts with main"), "{error}");
        std::mem::forget(shop);
    }

    /// Commits `a` on `branch` with `mode`, its content unchanged, and checks out `back`.
    fn set_mode(shop: &Shop, branch: &str, mode: &str, back: &str) {
        let git = |args: &[&str]| shop.git(args).unwrap();
        git(&["switch", "--quiet", branch]);
        let blob = git(&["rev-parse", "HEAD:a"]);
        git(&["update-index", "--cacheinfo", &format!("{mode},{blob},a")]);
        git(&["commit", "--quiet", "-m", mode]);
        git(&["reset", "--hard", "--quiet"]);
        git(&["switch", "--quiet", back]);
    }

    #[test]
    fn keeps_the_mode_that_changed_since_the_squash() {
        let mode = |shop: &Shop| shop.git(&["ls-tree", "HEAD", "a"]).unwrap()[..6].to_owned();
        // Main made it executable after the squash.
        let (shop, pr) = after_a_squash("update-mode-of-main");
        set_mode(&shop, "main", "100755", "branch");
        shop.merge("main", "main", "branch", std::slice::from_ref(&pr))
            .unwrap();
        assert_eq!(mode(&shop), "100755");
        assert_eq!(
            crate::run::read(shop.folder.join("a")).unwrap(),
            "1\nTWO\n3\n"
        );
        assert_eq!(shop.git(&["status", "--porcelain"]).unwrap(), "");
        std::mem::forget(shop);
        // And back: the PR's last head had it executable, main no longer.
        let (shop, pr) = after_a_squash("update-mode-of-main-back");
        shop.git(&["branch", "pr-x", "pr"]).unwrap();
        set_mode(&shop, "pr-x", "100755", "branch");
        set_mode(&shop, "branch", "100755", "branch");
        let head = shop.git(&["rev-parse", "pr-x"]).unwrap();
        let pr = Squashed { head, ..pr };
        shop.merge("main", "main", "branch", &[pr]).unwrap();
        assert_eq!(mode(&shop), "100644");
        assert_eq!(shop.git(&["status", "--porcelain"]).unwrap(), "");
        std::mem::forget(shop);
        // The branch made it executable, main kept it.
        let (shop, pr) = after_a_squash("update-mode-of-branch");
        set_mode(&shop, "branch", "100755", "branch");
        shop.merge("main", "main", "branch", &[pr]).unwrap();
        assert_eq!(mode(&shop), "100755");
        std::mem::forget(shop);
    }

    /// #7 squashed, then #8, which made `a` executable and nothing else. `from` is where #8's
    /// branch starts. Returns #8 with its head checked out as `pr8`, back on `branch`.
    fn squash_a_mode(shop: &Shop, from: &str) -> Squashed {
        let git = |args: &[&str]| shop.git(args).unwrap();
        git(&["branch", "pr8", from]);
        if from != "pr" {
            // The same content as #7, in a commit of its own.
            git(&["switch", "--quiet", "pr8"]);
            std::fs::write(shop.folder.join("a"), "1\ntwo\n3\n").unwrap();
            git(&["commit", "--quiet", "-am", "a, again"]);
        }
        set_mode(shop, "pr8", "100755", "branch");
        set_mode(shop, "main", "100755", "branch");
        Squashed {
            number: 8,
            head: git(&["rev-parse", "pr8"]),
            merged: git(&["rev-parse", "main"]),
        }
    }

    #[test]
    fn takes_the_latest_squash_whatever_the_order() {
        let mode = |shop: &Shop| shop.git(&["ls-tree", "HEAD", "a"]).unwrap()[..6].to_owned();
        for (name, first) in [("update-latest-first", 7), ("update-latest-last", 8)] {
            let (shop, pr7) = after_a_squash(name);
            // #8 went on from #7, the branch from #8, and then removed the bit again.
            let pr8 = squash_a_mode(&shop, "pr");
            shop.git(&["merge", "--quiet", "-m", "m", "pr8"]).unwrap();
            set_mode(&shop, "branch", "100644", "branch");
            let held = if first == 7 { [pr7, pr8] } else { [pr8, pr7] };
            shop.merge("main", "main", "branch", &held).unwrap();
            assert_eq!(mode(&shop), "100644", "#{first} first");
            assert_eq!(
                crate::run::read(shop.folder.join("a")).unwrap(),
                "1\nTWO\n3\n"
            );
            assert_eq!(shop.git(&["status", "--porcelain"]).unwrap(), "");
            std::mem::forget(shop);
        }
    }

    #[test]
    fn squashes_without_a_latest_are_a_conflict() {
        for (name, first) in [("update-no-latest-first", 7), ("update-no-latest-last", 8)] {
            let (shop, pr7) = after_a_squash(name);
            // Neither head holds the other, and they differ in the mode.
            let pr8 = squash_a_mode(&shop, "pr^");
            let git = |args: &[&str]| shop.git(args).unwrap();
            git(&["merge", "--quiet", "-s", "ours", "-m", "m", "pr8"]);
            let held = if first == 7 { [pr7, pr8] } else { [pr8, pr7] };
            let error = shop.merge("main", "main", "branch", &held).unwrap_err();
            assert!(
                error.contains("conflicts with main"),
                "#{first} first: {error}"
            );
            std::mem::forget(shop);
        }
    }

    #[test]
    fn a_link_that_takes_the_place_of_a_file_is_a_conflict() {
        // Git gives the file a path of its own, which no squashed PR changed.
        let (shop, pr) = after_a_squash("update-mode-link");
        set_mode(&shop, "main", "120000", "branch");
        let error = shop.merge("main", "main", "branch", &[pr]).unwrap_err();
        assert!(error.contains("conflicts with main"), "{error}");
        std::mem::forget(shop);
    }

    /// A manifest with a conflict, as `git checkout --conflict=diff3` writes it.
    fn conflict(ours: &str, before: &str, theirs: &str) -> String {
        let marks = ["<", "|", "=", ">"].map(|mark| mark.repeat(7));
        let [start, base, middle, end] = marks;
        format!(
            "a = 1\n{start} ours\n{ours}{base} base\n{before}{middle}\n{theirs}{end} theirs\nz = 1\n"
        )
    }

    #[test]
    fn additions_of_both_sides_stay() {
        for (ours, theirs, expected) in [
            ("b = 1\n", "c = 1\n", "b = 1\nc = 1\n"),
            ("b = 1\n", "b = 1\nc = 1\n", "b = 1\nc = 1\n"),
            ("    \"b\",\n", "    \"c\",\n", "    \"b\",\n    \"c\",\n"),
            (
                "# B.\nb = { path = \"b\", features = [\"x\"] }\n",
                "\nc = 1\n",
                "# B.\nb = { path = \"b\", features = [\"x\"] }\n\nc = 1\n",
            ),
            // The same on both sides, so it needs no order.
            ("[b]\nc = 1\n", "[b]\nc = 1\n", "[b]\nc = 1\n"),
        ] {
            let settled = both(&conflict(ours, "", theirs));
            assert_eq!(settled, Some(format!("a = 1\n{expected}z = 1\n")));
        }
        assert_eq!(both("a = 1\n"), Some("a = 1\n".into()));
    }

    #[test]
    fn other_changes_of_the_manifest_are_a_conflict() {
        for (ours, before, theirs) in [
            // Changed or removed.
            ("b = 2\n", "b = 1\n", "b = 3\n"),
            ("", "b = 1\n", "b = 2\n"),
            // One entry, two values.
            ("b = 1\n", "", "b = 2\n"),
            // `c` would move into the new table.
            ("[b]\n", "", "c = 1\n"),
            ("c = 1\n", "", "[[b]]\n"),
            // Parts of a value.
            ("b = [\n", "", "c = 1\n"),
            ("c = 1\n", "", "]\n"),
        ] {
            let settled = both(&conflict(ours, before, theirs));
            assert_eq!(settled, None, "{ours}{before}{theirs}");
        }
        let cut = conflict("b = 1\n", "", "c = 1\n");
        assert_eq!(both(&cut[..cut.len() - 20]), None);
    }
}
