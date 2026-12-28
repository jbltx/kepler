//! Merges `main` into the branch of a PR, and pushes the result.
//!
//! PRs that add a crate or a dependency all change `Cargo.lock`, so each merge makes the others
//! conflict. This settles only what has one right answer:
//! - `Cargo.lock` is made again: the versions of `main`, plus what the branch needs.
//! - In the `Cargo.toml` of the root, lines that both sides add at the same place are all kept.
//!
//! Anything else is for a person or an agent, so it stops and names the files.
//!
//! A merge that git settles can still not build, such as a match arm that the other side made
//! unreachable. So each merge must pass Clippy, as in CI, before anything is pushed.
//!
//! A PR can need others that are still open: a stack. Then each branch gets the one below it, from
//! the bottom up. All branches are pushed at once, or none. It never force-pushes, so if somebody
//! pushed in the meantime, git refuses.

use std::{
    path::{Path, PathBuf},
    process::Stdio,
};

use serde_json::Value;

use crate::{
    Result,
    run::{bytes_in, command, output},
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

/// One branch to update, and the branches that go into it before `main`.
#[derive(Debug, PartialEq, Eq)]
struct Step {
    branch: String,
    below: Vec<String>,
}

/// `target` is the number of a PR, or a branch on GitHub.
pub fn run(target: &str) -> Result {
    let steps = steps(&open_prs()?, target)?;
    let place = |branch: &str| format!("refs/remotes/origin/{branch}");
    let mut fetch = vec!["fetch".to_owned(), "--quiet".into(), "origin".into()];
    fetch.push(format!("+refs/heads/main:{MAIN}"));
    for step in &steps {
        let branch = &step.branch;
        fetch.push(format!("+refs/heads/{branch}:{}", place(branch)));
    }
    output("git", &fetch.iter().map(String::as_str).collect::<Vec<_>>())?;

    let shop = Shop::new()?;
    let mut done: Vec<(&str, String)> = vec![];
    let mut push = vec![];
    for step in &steps {
        let branch = &step.branch;
        let before = output("git", &["rev-parse", &place(branch)])?;
        shop.git(&["reset", "--hard", "--quiet", &before])?;
        let below = step.below.iter().map(|name| {
            let made = done.iter().find(|(branch, _)| branch == name);
            made.map(|(_, commit)| (name.as_str(), commit.as_str()))
        });
        for (name, commit) in below.flatten().chain([("main", MAIN)]) {
            shop.merge(name, commit, branch)?;
        }
        shop.refuse_markers(branch)?;
        let after = shop.git(&["rev-parse", "HEAD"])?;
        if after == before {
            println!("{branch}: has everything already");
        } else {
            println!(
                "{branch}: {} -> {}, checking it with Clippy",
                &before[..10],
                &after[..10]
            );
            clippy(&shop.folder, &shop.target, branch)?;
            push.push(format!("{after}:refs/heads/{branch}"));
        }
        done.push((branch, after));
    }
    if push.is_empty() {
        return Ok(());
    }
    let mut args = vec!["push", "--quiet", "--atomic", "origin"];
    args.extend(push.iter().map(String::as_str));
    output("git", &args)?;
    println!(
        "pushed. The new commits need the status `review` again. Pull before you work on in another \
         checkout"
    );
    Ok(())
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
        below: below.iter().map(|other| other.branch.clone()).collect(),
    });
    Ok(())
}

/// A checkout of its own, so that no other one changes.
struct Shop {
    folder: PathBuf,
    /// Where Clippy builds, shared with the checkout around it so that it builds less.
    target: PathBuf,
}

impl Shop {
    fn new() -> Result<Self> {
        let target = std::env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into());
        let root = std::env::current_dir().map_err(|e| e.to_string())?;
        // Two runs at once don't share it.
        let name = format!("update-{}", std::process::id());
        let folder = root.join(&target).join(name);
        let path = folder.display().to_string();
        output(
            "git",
            &["worktree", "add", "--detach", "--quiet", &path, MAIN],
        )?;
        let target = root.join(target);
        Ok(Self { folder, target })
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        let bytes = bytes_in(&self.folder, "git", args)?;
        Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
    }

    /// Merges a commit into `branch`, which is checked out here. `name` is what it is called.
    fn merge(&self, name: &str, commit: &str, branch: &str) -> Result {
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
        if files.contains(&MANIFEST) && self.keep_additions()? {
            files.retain(|file| *file != MANIFEST);
        }
        files.retain(|file| *file != LOCK);
        if !files.is_empty() {
            return Err(format!(
                "{branch} conflicts with {name}. Merge it by hand, nothing was pushed:\n  {}",
                files.join("\n  ")
            ));
        }
        // From the commit that comes in: what is on `main` was tested.
        self.git(&["checkout", commit, "--", LOCK])?;
        bytes_in(&self.folder, "cargo", &["update", "--workspace", "--quiet"]).map_err(|why| {
            format!("{branch}: can't make {LOCK} again, nothing was pushed\n{why}")
        })?;
        self.git(&["add", LOCK, MANIFEST])?;
        self.git(&["commit", "--quiet", "-m", &message]).map(|_| ())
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

/// Runs Clippy on a checkout as CI does, and names the errors if it fails.
fn clippy(folder: &Path, target: &Path, branch: &str) -> Result {
    let target = target.display().to_string();
    let args = [
        "clippy",
        "--workspace",
        "--all-targets",
        "--locked",
        "--quiet",
        "--message-format=short",
        "--target-dir",
        &target,
        "--",
        "-D",
        "warnings",
    ];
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

    #[test]
    fn reads_dependencies() {
        let body = "Adds x.\n\nDepends on #12 and https://github.com/a/b/pull/7.\n- depends on #9\nSee #3.";
        assert_eq!(needs(body), [7, 9, 12]);
        assert!(needs("It depends on #4.").is_empty());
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
