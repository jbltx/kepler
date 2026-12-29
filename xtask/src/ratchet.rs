//! After a merge, writes the numbers that got better to `gates/baselines`, through a PR of its own.
//!
//! CI runs the gates on each commit of `main`. Its job `baselines` then runs this, on that commit,
//! with what the gates measured in `MEASURED`, and in `MEASURED_BENCHES` from the part `benches`. The PR changes nothing but baselines, so the job sets
//! `gate` and `review` on it and turns on auto-merge: these very numbers were measured on this very
//! tree. It only ever makes a baseline stricter. The owner makes one looser by hand.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{
    Result, baselines,
    run::{command, output},
};

/// The branch of the PR. One at a time: a new run replaces what an open one holds.
const BRANCH: &str = "baselines/stricter";
/// Who the commit comes from.
const NAME: &str = "github-actions[bot]";
const EMAIL: &str = "41898282+github-actions[bot]@users.noreply.github.com";

/// Where CI gives what each part measured.
const MEASURED: [&str; 2] = ["MEASURED", "MEASURED_BENCHES"];
/// The checks that the PR needs, set by the job itself: a PR of its token starts no workflow.
const STATUSES: [(&str, &str); 4] = [
    ("gate", "only baselines, measured on these files"),
    ("review", "only baselines, which only get stricter"),
    // Set here because review-record.yml never runs on this PR, and a bot's PR needs no record.
    (
        "review-record",
        "a bot opened this PR, so it needs no record",
    ),
    (
        crate::gate_review::CONTEXT,
        "only baselines, which only get stricter",
    ),
];

pub fn run() -> Result {
    let parts = MEASURED.map(|name| (name, std::env::var(name).unwrap_or_default()));
    let measured = merged(&parts)?;
    if measured.is_empty() {
        println!("the gates measured nothing");
        return Ok(());
    }
    let measured = Value::Object(measured);
    let tested = output("git", &["rev-parse", "HEAD"])?;
    // The numbers belong to this tree. A newer `main` gets a run of its own.
    if fetch_main()? != tested {
        println!("`main` moved since {tested}, its own run measures again");
        return Ok(());
    }
    let changed = baselines::tightened(&measured, |gate| baseline_at(&tested, gate))?;
    if changed.is_empty() {
        println!("no baseline got stricter");
        return Ok(());
    }
    let subject = output("git", &["log", "-1", "--format=%s", &tested])?;
    let title = format!(
        "chore(baselines): stricter after {}",
        after(&subject, &tested)
    );
    let mut body =
        format!("The gates measured better numbers on {tested}. They are the new baselines:\n");
    let mut files = vec![];
    for (gate, before, after) in &changed {
        body += &format!("\n{}:\n", gate.what);
        for line in baselines::changes(gate, before, after) {
            body += &format!("\n- {line}");
        }
        body += "\n";
        files.push((gate.file(), baselines::show(after)));
    }
    let commit = commit_files(&tested, &files, &title)?;
    // Not `main`: only the branch of this PR, which nobody else writes.
    let refspec = format!("+{commit}:refs/heads/{BRANCH}");
    output("git", &["push", "--quiet", "origin", &refspec])?;
    let repo = repo()?;
    for (context, why) in STATUSES {
        output(
            "gh",
            &[
                "api",
                &format!("repos/{repo}/statuses/{commit}"),
                "-f",
                "state=success",
                "-f",
                &format!("context={context}"),
                "-f",
                &format!("description={why}"),
            ],
        )?;
    }
    // `--head` matches a fork's branch of the same name too, so only this repository's PR counts.
    let open = output(
        "gh",
        &[
            "pr",
            "list",
            "--repo",
            &repo,
            "--base",
            "main",
            "--head",
            BRANCH,
            "--state",
            "open",
            "--json",
            "url,headRefOid,isCrossRepository",
        ],
    )?;
    let url = match ours(&open, &commit)? {
        None => output(
            "gh",
            &[
                "pr", "create", "--repo", &repo, "--base", "main", "--head", BRANCH, "--title",
                &title, "--body", &body,
            ],
        )?,
        Some(open) => {
            output(
                "gh",
                &["pr", "edit", &open, "--title", &title, "--body", &body],
            )?;
            open
        }
    };
    merge(&url, &commit, |args| output("gh", args))?;
    println!("baselines stricter with {url}");
    Ok(())
}

/// The gates that each part measured, as one object. Each part has gates of its own.
fn merged(parts: &[(&str, String)]) -> Result<serde_json::Map<String, Value>> {
    let mut all = serde_json::Map::new();
    for (name, text) in parts {
        if text.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(text).map_err(|e| format!("{name}: {e}"))?;
        let Value::Object(gates) = value else {
            return Err(format!("{name}: not an object"));
        };
        for (gate, numbers) in gates {
            if all.insert(gate.clone(), numbers).is_some() {
                return Err(format!("{name}: two parts measured {gate}"));
            }
        }
    }
    Ok(all)
}

/// Merges the PR once its checks pass. Only these numbers: if the branch moved since, GitHub refuses.
/// The job set the PR's statuses itself, so it is often mergeable already, and then GitHub refuses
/// auto-merge with "clean status". It merges it right away instead.
fn merge(url: &str, commit: &str, mut gh: impl FnMut(&[&str]) -> Result<String>) -> Result {
    let squash = [
        "pr",
        "merge",
        url,
        "--squash",
        "--match-head-commit",
        commit,
    ];
    let mut auto = squash.to_vec();
    auto.insert(3, "--auto");
    match gh(&auto) {
        Err(e) if e.contains("clean status") => gh(&squash).map(drop),
        done => done.map(drop),
    }
}

/// The URL of this repository's open PR, from `gh pr list --json url,headRefOid,isCrossRepository`.
/// It must hold the commit that was just pushed, or somebody else wrote the branch.
fn ours(list: &str, commit: &str) -> Result<Option<String>> {
    let list: Value = serde_json::from_str(list).map_err(|e| format!("gh pr list: {e}"))?;
    let list = list.as_array().ok_or("gh pr list gave no list")?;
    let Some(pr) = list.iter().find(|pr| pr["isCrossRepository"] == false) else {
        return Ok(None);
    };
    let url = pr["url"].as_str().ok_or("a PR without a URL")?;
    match pr["headRefOid"].as_str() {
        Some(head) if head == commit => Ok(Some(url.to_owned())),
        head => Err(format!(
            "{url} holds {}, not {commit}",
            head.unwrap_or("nothing")
        )),
    }
}

/// What the baselines come after: the PR that the commit merged, or else the commit.
fn after(subject: &str, commit: &str) -> String {
    let number = subject
        .strip_suffix(')')
        .and_then(|rest| rest.rsplit_once("(#"))
        .map(|(_, digits)| digits)
        .filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    match number {
        Some(number) => format!("#{number}"),
        None => commit.chars().take(10).collect(),
    }
}

pub fn repo() -> Result<String> {
    match std::env::var("GITHUB_REPOSITORY") {
        Ok(repo) if !repo.is_empty() => Ok(repo),
        _ => output(
            "gh",
            &[
                "repo",
                "view",
                "--json",
                "nameWithOwner",
                "--jq",
                ".nameWithOwner",
            ],
        ),
    }
}

fn fetch_main() -> Result<String> {
    let refspec = "+refs/heads/main:refs/remotes/origin/main";
    output("git", &["fetch", "--quiet", "origin", refspec])?;
    output("git", &["rev-parse", "origin/main"])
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

/// A commit on top of `base` with these files, made without a checkout.
fn commit_files(base: &str, files: &[(PathBuf, String)], message: &str) -> Result<String> {
    let index = std::env::temp_dir().join(format!("kepler-baselines-{}", std::process::id()));
    let git = |args: &[&str], index: Option<&Path>| {
        let mut git = command("git", &["-c", &format!("user.name={NAME}")]);
        git.args(["-c", &format!("user.email={EMAIL}")]).args(args);
        if let Some(index) = index {
            git.env("GIT_INDEX_FILE", index);
        }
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
        git(&["read-tree", base], Some(&index))?;
        for (path, text) in files {
            let blob = index.with_extension("blob");
            std::fs::write(&blob, text).map_err(|e| e.to_string())?;
            let id = git(&["hash-object", "-w", &blob.display().to_string()], None);
            let _ = std::fs::remove_file(&blob);
            let info = format!("100644,{},{}", id?, path.display());
            git(
                &["update-index", "--add", "--cacheinfo", &info],
                Some(&index),
            )?;
        }
        let tree = git(&["write-tree"], Some(&index))?;
        git(&["commit-tree", &tree, "-p", base, "-m", message], None)
    })();
    let _ = std::fs::remove_file(&index);
    made
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sets_the_check_that_loosening_yml_would() {
        let contexts: Vec<&str> = STATUSES.iter().map(|(c, _)| *c).collect();
        assert_eq!(contexts, ["gate", "review", "review-record", "loosening"]);
    }

    #[test]
    fn names_the_pr_that_merged() {
        let commit = "0123456789abcdef";
        assert_eq!(after("feat(ecs): keep rows (#277)", commit), "#277");
        assert_eq!(after("fix: (#12) is fixed", commit), "0123456789");
        assert_eq!(after("fix: a (#)", commit), "0123456789");
        assert_eq!(after("fix: a (#1a)", commit), "0123456789");
    }

    #[test]
    fn only_merges_its_own_pr_with_its_own_commit() {
        let pr = |url: &str, head: &str, fork: bool| {
            format!(r#"{{"url":"{url}","headRefOid":"{head}","isCrossRepository":{fork}}}"#)
        };
        let list = |prs: &[String]| format!("[{}]", prs.join(","));
        let (fork, own) = (pr("f", "abc", true), pr("o", "abc", false));
        assert_eq!(ours("[]", "abc"), Ok(None));
        assert_eq!(ours(&list(std::slice::from_ref(&fork)), "abc"), Ok(None));
        assert_eq!(
            ours(&list(&[fork.clone(), own.clone()]), "abc"),
            Ok(Some("o".into()))
        );
        assert!(ours(&list(&[own]), "def").is_err());
        assert!(
            ours(
                &list(&[pr("o", "", false).replace(r#""headRefOid":"","#, "")]),
                "abc"
            )
            .is_err()
        );
        assert!(ours("{}", "abc").is_err());
    }

    #[test]
    fn merges_at_once_only_when_already_mergeable() {
        let run = |answers: Vec<Result<String>>| {
            let mut answers = answers.into_iter();
            let mut calls = vec![];
            let result = merge("u", "abc", |args| {
                calls.push(args.join(" "));
                answers.next().expect("one call too many")
            });
            (result, calls)
        };
        let auto = "pr merge u --auto --squash --match-head-commit abc";
        let now = "pr merge u --squash --match-head-commit abc";
        assert_eq!(run(vec![Ok(String::new())]), (Ok(()), vec![auto.into()]));
        let clean = "GraphQL: Pull request Pull request is in clean status \
                     (enablePullRequestAutoMerge)";
        assert_eq!(
            run(vec![Err(clean.into()), Ok(String::new())]),
            (Ok(()), vec![auto.into(), now.into()])
        );
        assert_eq!(
            run(vec![Err(clean.into()), Err("moved".into())]),
            (Err("moved".into()), vec![auto.into(), now.into()])
        );
        assert_eq!(
            run(vec![Err("head moved".into())]),
            (Err("head moved".into()), vec![auto.into()])
        );
    }

    /// CI runs this after each merge, with what the gates measured on `main`.
    #[test]
    fn ci_runs_it_on_main() {
        let ci = include_str!("../../.github/workflows/ci.yml");
        assert!(
            ci.contains("run: cargo xtask ratchet"),
            "no ratchet in ci.yml"
        );
        assert!(ci.contains("MEASURED: ${{ needs.part.outputs.measured }}"));
        assert!(ci.contains("MEASURED_BENCHES: ${{ needs.part.outputs.benched }}"));
        assert!(ci.contains("measured: ${{ steps.measured.outputs.tests }}"));
        assert!(ci.contains("benched: ${{ steps.measured.outputs.benches }}"));
        assert!(ci.contains(
            "if: (matrix.part == 'tests' || matrix.part == 'benches') && github.event_name == 'push'"
        ));
    }

    #[test]
    fn takes_the_gates_of_every_part() {
        let parts = |tests: &str, benches: &str| {
            merged(&[
                ("MEASURED", tests.into()),
                ("MEASURED_BENCHES", benches.into()),
            ])
        };
        let all = parts(r#"{"coverage":{"a":1}}"#, r#"{"benches":{"a/b":2}}"#).unwrap();
        assert_eq!(
            Value::Object(all),
            serde_json::json!({ "coverage": { "a": 1 }, "benches": { "a/b": 2 } })
        );
        assert!(parts("", " ").unwrap().is_empty());
        assert_eq!(parts(r#"{"coverage":{}}"#, "").unwrap().len(), 1);
        assert!(parts(r#"{"coverage":{}}"#, r#"{"coverage":{}}"#).is_err());
        assert!(parts("[]", "").is_err());
        assert!(parts("{", "").is_err());
    }
}
