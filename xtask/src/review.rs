//! The record of a PR's review, in one format that a script can count.
//!
//! A code PR needs one of these:
//! - one comment that starts with `Review (<model>, <effort>): P0 n, P1 n, P2 n, P3 n`, from an
//!   account that can write to the repository, or from the review app of decision 0011
//! - a line `No review: <reason>` in the description, for a change that `can_skip` lets through
//!
//! `cargo xtask rules` checks the PR that `KEPLER_PR_NUMBER` names. `cargo xtask reviews` counts the
//! records of merged PRs, for a retrospective.

use std::collections::BTreeMap;

use serde_json::Value;

use crate::{Result, run::output};

/// Set by CI on a PR, once the review may be there: its number. Without it, `rules` doesn't look.
const NUMBER: &str = "KEPLER_PR_NUMBER";

/// What `gh` reads of each PR.
pub const FIELDS: &str = "number,title,body,author,comments,files";

/// The most lines that a fix without a review changes, without its docs and tests.
const SMALL: u64 = 20;

/// How hard the reviewer looked, as Claude and Codex name it.
const EFFORTS: [&str; 6] = ["minimal", "low", "medium", "high", "xhigh", "max"];

/// The most PRs that `reviews` lists. GitHub's search finds no more than 1000.
const MOST: usize = 1000;

/// Paths that always need a review: the simulation, and what only the owner changes.
const ALWAYS: [&str; 5] = ["crates/sim/", "gates/", ".github/", "xtask/", ".cargo/"];

/// What a review found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Review {
    pub model: String,
    pub effort: String,
    /// How many findings of P0 to P3.
    pub found: [u32; 4],
}

/// The bot of CI's own workflows, as `gh` names it.
const CI_BOT: &str = "app/github-actions";

/// What a PR has on record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Record {
    /// One review per round, oldest first. The review app reviews again until a round finds no
    /// P0 to P2, at most 10 rounds.
    Review(Vec<Review>),
    /// Nobody reviewed it, and the description says why.
    Excuse(String),
    /// Only docs, or a PR that CI's own bot opened, such as stricter baselines: it needs no record.
    Exempt,
}

/// Checks the record of the PR that CI names.
pub fn check(problems: &mut Vec<String>) -> Result {
    let number = std::env::var(NUMBER).unwrap_or_default();
    if number.is_empty() {
        return Ok(());
    }
    let pr = output("gh", &["pr", "view", &number, "--json", FIELDS])?;
    let pr: Value = serde_json::from_str(&pr).map_err(|e| format!("gh pr view {number}: {e}"))?;
    if let Err(why) = record(&pr, &mut can_write) {
        problems.push(format!(
            "the PR's review: {why}. A review is one comment that starts with `Review (<model>, \
             <effort>): P0 n, P1 n, P2 n, P3 n`. Efforts: {}. See AGENTS.md",
            EFFORTS.join(", ")
        ));
    }
    Ok(())
}

/// The record of a PR, from `gh pr view --json` with `FIELDS`. `can_write` says whether an
/// account can write to the repository.
pub fn record(pr: &Value, can_write: &mut dyn FnMut(&str) -> Result<bool>) -> Result<Record> {
    // Only CI's bot. The steward app is a bot too, but it writes code like a worker, so its PRs
    // get the review app's record like everybody's.
    if pr["author"]["is_bot"].as_bool() == Some(true) && pr["author"]["login"] == CI_BOT {
        return Ok(Record::Exempt);
    }
    let files = files(pr);
    if files.iter().all(|(file, _)| is_docs(file)) {
        return Ok(Record::Exempt);
    }
    let comments = pr["comments"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let mut reviews = Vec::new();
    for comment in comments {
        if let Some(review) = parse(comment["body"].as_str().unwrap_or_default())
            && is_trusted(comment, can_write)?
        {
            reviews.push(review);
        }
    }
    if !reviews.is_empty() {
        return Ok(Record::Review(reviews));
    }
    let Some(reason) = excuse(pr["body"].as_str().unwrap_or_default()) else {
        return Err("no review comment and no line `No review: <reason>`".into());
    };
    let title = pr["title"].as_str().unwrap_or_default();
    can_skip(title, &files).map_err(|why| format!("`No review:` doesn't hold: {why}"))?;
    Ok(Record::Excuse(reason))
}

/// Apps that review (decision 0011). `gh` names an app without its `[bot]`, as a user of that name
/// would be, so their records are checked by who wrote the very comment.
const REVIEW_APPS: [&str; 1] = ["agents-crew-review"];

/// Anybody can comment on a public repository. Only who can write to it reviews. The association
/// rules out strangers without a question to GitHub, but a member or a collaborator may only read.
/// A review app's record asks `can_write` about `<app>[bot]@<comment id>`.
fn is_trusted(comment: &Value, can_write: &mut dyn FnMut(&str) -> Result<bool>) -> Result<bool> {
    let login = comment["author"]["login"].as_str().unwrap_or_default();
    if REVIEW_APPS.contains(&login) {
        let id = comment["url"]
            .as_str()
            .and_then(|url| url.rsplit_once("#issuecomment-"))
            .map(|(_, id)| id)
            .filter(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()));
        return match id {
            Some(id) => can_write(&format!("{login}[bot]@{id}")),
            None => Ok(false),
        };
    }
    let known = ["OWNER", "MEMBER", "COLLABORATOR"]
        .contains(&comment["authorAssociation"].as_str().unwrap_or(""));
    // A login goes into a URL, and an app's has no permission to ask for.
    let is_login =
        !login.is_empty() && login.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    Ok(known && is_login && can_write(login)?)
}

/// Whether an account can write to this repository, as GitHub says. `maintain` reads as `write`.
/// `<app>[bot]@<comment id>`: whether that app's bot wrote that comment.
pub fn can_write(login: &str) -> Result<bool> {
    if let Some((bot, id)) = login.split_once("[bot]@") {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{id}");
        let who = output(
            "gh",
            &["api", &path, "--jq", r#".user.login + " " + .user.type"#],
        )?;
        return Ok(who.trim() == format!("{bot}[bot] Bot"));
    }
    let path = format!("repos/{{owner}}/{{repo}}/collaborators/{login}/permission");
    let permission = output("gh", &["api", &path, "--jq", ".permission"])?;
    Ok(["admin", "write"].contains(&permission.as_str()))
}

/// The files of a PR, with the lines each changes.
fn files(pr: &Value) -> Vec<(String, u64)> {
    let lines = |file: &Value, key: &str| file[key].as_u64().unwrap_or(0);
    pr["files"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|file| {
            let path = file["path"].as_str().unwrap_or_default().to_owned();
            let changed = lines(file, "additions").saturating_add(lines(file, "deletions"));
            (path, changed)
        })
        .collect()
}

/// The review in the first line of a comment: `Review (<model>, <effort>): P0 n, P1 n, P2 n,
/// P3 n`, then nothing or a `.` and more.
pub fn parse(comment: &str) -> Option<Review> {
    let line = comment.lines().next()?;
    let rest = line.strip_prefix("Review (")?;
    let (who, rest) = rest.split_once("): ")?;
    let (model, effort) = who.split_once(", ")?;
    let is_name = |c: char| c.is_ascii_alphanumeric() || ".-_".contains(c);
    if model.is_empty() || !model.chars().all(is_name) || !EFFORTS.contains(&effort) {
        return None;
    }
    let mut found = [0; 4];
    let mut rest = rest;
    for (level, count) in found.iter_mut().enumerate() {
        let start = if level == 0 {
            "P0 "
        } else {
            &format!(", P{level} ")
        };
        rest = rest.strip_prefix(start)?;
        let digits = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        let (number, after) = rest.split_at(digits);
        // `07` would read as 7, but nobody writes it, so a typo is more likely.
        if number.is_empty() || (number.len() > 1 && number.starts_with('0')) {
            return None;
        }
        *count = number.parse().ok()?;
        rest = after;
    }
    (rest.is_empty() || rest.starts_with('.')).then(|| Review {
        model: model.to_owned(),
        effort: effort.to_owned(),
        found,
    })
}

/// The reason in a line `No review: <reason>`.
fn excuse(description: &str) -> Option<String> {
    description
        .lines()
        .filter_map(|line| line.strip_prefix("No review:"))
        .map(str::trim)
        .find(|reason| !reason.is_empty())
        .map(str::to_owned)
}

/// Whether a change can merge without a review: only docs and tests, or a small fix outside the
/// simulation and the gates. `files` are those that the PR changes, with the number of changed
/// lines.
pub fn can_skip(title: &str, files: &[(String, u64)]) -> Result {
    let start = title.split(':').next().unwrap_or_default();
    if start.ends_with('!') {
        return Err("it breaks something, so it needs a review".into());
    }
    let mut code = files
        .iter()
        .filter(|(file, _)| !is_docs(file) && !is_test(file));
    let Some((first, _)) = code.clone().next() else {
        return Ok(());
    };
    if start.split('(').next() != Some("fix") {
        return Err(format!("{first} isn't docs or a test, and it isn't a fix"));
    }
    if let Some((file, _)) = code.clone().find(|(file, _)| always_reviewed(file)) {
        return Err(format!("{file} always needs a review"));
    }
    let lines = code.try_fold(0_u64, |sum, (_, lines)| sum.checked_add(*lines));
    if lines.is_none_or(|lines| lines > SMALL) {
        return Err(format!("it changes more than {SMALL} lines of code"));
    }
    Ok(())
}

fn always_reviewed(file: &str) -> bool {
    let name = file.rsplit('/').next().unwrap_or(file);
    ALWAYS.iter().any(|start| file.starts_with(start))
        || ["rust-toolchain.toml", "clippy.toml"].contains(&name)
}

fn is_docs(file: &str) -> bool {
    file.starts_with("docs/") || file.ends_with(".md")
}

fn is_test(file: &str) -> bool {
    file.split('/')
        .any(|part| part == "tests" || part == "tests.rs")
}

/// `cargo xtask reviews`: the record of each PR merged since a day, and the sums.
pub fn count(since: Option<&str>) -> Result {
    let most = MOST.to_string();
    let mut args = vec![
        "pr", "list", "--state", "merged", "--limit", &most, "--json", FIELDS,
    ];
    let search = since.map(|day| format!("merged:>={day}"));
    if let Some(search) = &search {
        args.extend(["--search", search]);
    }
    let list: Value =
        serde_json::from_str(&output("gh", &args)?).map_err(|e| format!("gh pr list: {e}"))?;
    let prs = list.as_array().ok_or("gh pr list gave no list")?;
    complete(prs.len())?;
    // Each reviewer once, however many PRs they reviewed.
    let mut known = BTreeMap::<String, bool>::new();
    let mut can_write = |login: &str| match known.get(login) {
        Some(yes) => Ok(*yes),
        None => {
            let yes = can_write(login)?;
            known.insert(login.to_owned(), yes);
            Ok(yes)
        }
    };
    print!("{}", report(prs, &mut can_write));
    Ok(())
}

/// Sums over a cut list would look whole, so a full one is refused.
fn complete(found: usize) -> Result {
    if found >= MOST {
        return Err(format!(
            "gh pr list stops at {MOST} PRs, so the sums would miss some. Give a later --since"
        ));
    }
    Ok(())
}

/// A line for each PR, oldest first, then the sums.
fn report(prs: &[Value], can_write: &mut dyn FnMut(&str) -> Result<bool>) -> String {
    let mut prs: Vec<&Value> = prs.iter().collect();
    prs.sort_by_key(|pr| pr["number"].as_u64());
    let mut lines = String::new();
    let mut kinds = BTreeMap::<&str, u32>::new();
    // By model and effort: how many reviews, and what they found.
    let mut by = BTreeMap::<(String, String), (u32, [u32; 4])>::new();
    for pr in prs {
        let number = pr["number"].as_u64().unwrap_or(0);
        let (kind, what) = match record(pr, can_write) {
            Ok(Record::Review(rounds)) => {
                let what = rounds
                    .iter()
                    .map(|review| {
                        format!(
                            "{}, {}: P0 {}, P1 {}, P2 {}, P3 {}",
                            review.model,
                            review.effort,
                            review.found[0],
                            review.found[1],
                            review.found[2],
                            review.found[3]
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" / ");
                for review in rounds {
                    let sum = by.entry((review.model, review.effort)).or_default();
                    sum.0 += 1;
                    for (total, n) in sum.1.iter_mut().zip(review.found) {
                        *total += n;
                    }
                }
                ("reviewed", what)
            }
            Ok(Record::Excuse(reason)) => ("no review", reason),
            Ok(Record::Exempt) => ("exempt", String::new()),
            Err(why) => ("missing", why),
        };
        *kinds.entry(kind).or_default() += 1;
        lines += &format!("#{number}\t{kind}\t{what}\n").replace("\t\n", "\n");
    }
    lines += "\n";
    for (kind, n) in kinds {
        lines += &format!("{kind}: {n}\n");
    }
    for ((model, effort), (n, found)) in by {
        let [p0, p1, p2, p3] = found;
        lines += &format!("{model}, {effort}: {n} reviews, P0 {p0}, P1 {p1}, P2 {p2}, P3 {p3}\n");
    }
    lines
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// The record, where everybody whom the association lets through can write.
    fn record(pr: &Value) -> Result<Record> {
        super::record(pr, &mut |_| Ok(true))
    }

    fn pr(title: &str, body: &str, comments: &[(&str, &str)], files: &[(&str, u64)]) -> Value {
        json!({
            "number": 7,
            "title": title,
            "body": body,
            "author": { "login": "jbltx", "is_bot": false },
            "comments": comments
                .iter()
                .map(|(who, body)| {
                    json!({ "author": { "login": "ana-b" }, "authorAssociation": who, "body": body })
                })
                .collect::<Vec<_>>(),
            "files": files
                .iter()
                .map(|(path, n)| json!({ "path": path, "additions": n, "deletions": 0 }))
                .collect::<Vec<_>>(),
        })
    }

    const CODE: (&str, u64) = ("apps/kepler/src/main.rs", 30);

    #[test]
    fn a_review_has_one_format() {
        let review = |model: &str, effort: &str, found| {
            Some(Review {
                model: model.into(),
                effort: effort.into(),
                found,
            })
        };
        assert_eq!(
            parse("Review (gpt-6.3-astra, low): P0 0, P1 1, P2 12, P3 0"),
            review("gpt-6.3-astra", "low", [0, 1, 12, 0])
        );
        assert_eq!(
            parse("Review (claude-opus-5-5, xhigh): P0 2, P1 0, P2 0, P3 3. Follow-up: #9\nMore"),
            review("claude-opus-5-5", "xhigh", [2, 0, 0, 3])
        );
        for text in [
            "",
            "Review (gpt, low): P0 0, P1 0, P2 0",
            "Review (gpt, low): P0 0, P1 0, P2 0, P3 0 and more",
            "Review (gpt, low): P0 0, P1 0, P2 0, P3 x",
            "Review (gpt, low): P0 0, P1 0, P2 0, P3 01",
            "Review (gpt, low): P0 0, P1 0, P2 0, P3 99999999999",
            "Review (gpt, low): P0 0, P1 0, P3 0, P2 0",
            "Review (gpt, low): P0 , P1 0, P2 0, P3 0",
            "Review (gpt, lazy): P0 0, P1 0, P2 0, P3 0",
            "Review (, low): P0 0, P1 0, P2 0, P3 0",
            "Review (g p t, low): P0 0, P1 0, P2 0, P3 0",
            "Review (gpt low): P0 0, P1 0, P2 0, P3 0",
            "Review (gpt, low) P0 0, P1 0, P2 0, P3 0",
            "Review gpt, low: P0 0, P1 0, P2 0, P3 0",
            "Codex review: one P2, filed as #490. No P0 or P1.",
            "Review (gpt-6.3-astra, low): one P2 and one P3, no P0 or P1.",
            "Note\nReview (gpt, low): P0 0, P1 0, P2 0, P3 0",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
    }

    #[test]
    fn a_code_pr_needs_one_review_from_who_can_write() {
        let good = ("OWNER", "Review (gpt, low): P0 0, P1 0, P2 0, P3 0");
        let found = record(&pr("feat: a", "", &[good], &[CODE]));
        assert!(matches!(found, Ok(Record::Review(_))), "{found:?}");
        for who in ["MEMBER", "COLLABORATOR"] {
            let found = record(&pr("feat: a", "", &[(who, good.1)], &[CODE]));
            assert!(matches!(found, Ok(Record::Review(_))), "{who}");
        }
        for comments in [
            &[][..],
            &[("NONE", good.1)],
            &[("CONTRIBUTOR", good.1)],
            &[("OWNER", "Codex review: one P2. No P0 or P1.")],
        ] {
            assert!(
                record(&pr("feat: a", "", comments, &[CODE])).is_err(),
                "{comments:?}"
            );
        }
        // Each round of the review app leaves a record: all count, oldest first.
        let found = record(&pr("feat: a", "", &[good, good], &[CODE]));
        assert!(matches!(found, Ok(Record::Review(rounds)) if rounds.len() == 2));
        // A stranger's comment doesn't make two.
        let stranger = ("NONE", good.1);
        let found = record(&pr("feat: a", "", &[stranger, good], &[CODE]));
        assert!(matches!(found, Ok(Record::Review(_))));
        // A review says more than an excuse.
        let found = record(&pr("fix: a", "No review: small", &[good], &[("a.rs", 1)]));
        assert!(matches!(found, Ok(Record::Review(_))));
    }

    #[test]
    fn the_review_app_reviews_when_its_bot_wrote_the_comment() {
        let good = "Review (gpt-6.3-astra, low): P0 0, P1 1, P2 0, P3 0";
        let mut by_app = pr("feat: a", "", &[("NONE", good)], &[CODE]);
        by_app["comments"][0]["author"]["login"] = json!("agents-crew-review");
        by_app["comments"][0]["url"] = json!("https://github.com/o/r/pull/7#issuecomment-123");
        let mut asked = Vec::new();
        let mut bot_wrote_it = |who: &str| {
            asked.push(who.to_owned());
            Ok(true)
        };
        assert!(matches!(
            super::record(&by_app, &mut bot_wrote_it),
            Ok(Record::Review(_))
        ));
        assert_eq!(asked, ["agents-crew-review[bot]@123"]);
        // A user who took the name: GitHub says another account wrote the comment.
        assert!(super::record(&by_app, &mut |_| Ok(false)).is_err());
        // No comment URL to ask about: not trusted.
        let mut no_url = by_app.clone();
        no_url["comments"][0]["url"] = json!("https://github.com/o/r/pull/7");
        assert!(super::record(&no_url, &mut |_| Ok(true)).is_err());
    }

    #[test]
    fn a_member_who_can_only_read_reviews_nothing() {
        let good = "Review (gpt, low): P0 0, P1 0, P2 0, P3 0";
        let mut asked = Vec::new();
        let mut read_only = |login: &str| {
            asked.push(login.to_owned());
            Ok(false)
        };
        for who in ["OWNER", "MEMBER", "COLLABORATOR"] {
            let pr = pr("feat: a", "", &[(who, good)], &[CODE]);
            assert!(super::record(&pr, &mut read_only).is_err(), "{who}");
        }
        assert_eq!(asked, ["ana-b"; 3]);
        // A reader's review doesn't make two either.
        let pr = pr("feat: a", "", &[("MEMBER", good), ("OWNER", good)], &[CODE]);
        let mut owner_writes = {
            let mut n = 0;
            move |_: &str| {
                n += 1;
                Ok(n == 2)
            }
        };
        assert!(matches!(
            super::record(&pr, &mut owner_writes),
            Ok(Record::Review(_))
        ));
        // A stranger, an app or a comment that isn't a review needs no question to GitHub.
        let mut app = pr.clone();
        app["comments"][0]["author"]["login"] = json!("app/codex");
        app["comments"][1]["authorAssociation"] = json!("NONE");
        let mut no = |login: &str| Err(format!("asked about {login}"));
        assert!(
            super::record(&app, &mut no)
                .unwrap_err()
                .contains("no review comment")
        );
        let excuse = super::record(&pr_with_note(), &mut no);
        assert_eq!(excuse, Ok(Record::Excuse("a typo".into())));
        // When GitHub can't say, the check fails rather than guess.
        let failed = super::record(&pr, &mut |_| Err("gh api failed".into()));
        assert_eq!(failed, Err("gh api failed".into()));
    }

    fn pr_with_note() -> Value {
        pr(
            "fix: a",
            "No review: a typo",
            &[("OWNER", "Looks fine.")],
            &[("src/a.rs", 1)],
        )
    }

    #[test]
    fn a_cut_list_is_refused() {
        assert!(complete(MOST - 1).is_ok());
        assert!(complete(MOST).unwrap_err().contains("--since"));
    }

    #[test]
    fn docs_and_bots_need_no_record() {
        let docs = pr("docs: a", "", &[], &[("docs/a.svg", 900), ("README.md", 9)]);
        assert_eq!(record(&docs), Ok(Record::Exempt));
        let mut bot = pr(
            "chore(baselines): a",
            "",
            &[],
            &[("gates/baselines/a.json", 9)],
        );
        assert!(record(&bot).is_err());
        bot["author"] = json!({ "login": "app/github-actions", "is_bot": true });
        assert_eq!(record(&bot), Ok(Record::Exempt));
        // The steward writes code: its PRs need a record.
        bot["author"] = json!({ "login": "app/agents-crew-steward", "is_bot": true });
        assert!(record(&bot).is_err());
    }

    #[test]
    fn an_excuse_has_a_reason_and_a_small_change() {
        let small = [("apps/kepler/src/main.rs", SMALL)];
        let found = |body: &str| record(&pr("fix(cli): a", body, &[], &small));
        assert_eq!(
            found("Docs.\r\n\r\nNo review: only a typo\r\n"),
            Ok(Record::Excuse("only a typo".into()))
        );
        for body in ["", "No review:", "No review:  \r\nMore", "Has No review: x"] {
            assert!(found(body).is_err(), "{body}");
        }
        let big = record(&pr("fix(cli): a", "No review: x", &[], &[CODE]));
        assert!(big.unwrap_err().contains("more than 20 lines"));
    }

    #[test]
    fn only_docs_tests_and_small_fixes_skip_a_review() {
        let check = |title: &str, files: &[(&str, u64)]| {
            let files: Vec<_> = files.iter().map(|(f, n)| ((*f).to_owned(), *n)).collect();
            can_skip(title, &files).is_ok()
        };
        let docs = [
            ("docs/a.svg", 900),
            ("README.md", 900),
            ("crates/sim/ecs/tests/a.rs", 900),
            ("apps/editor/src/hub/tests.rs", 900),
        ];
        assert!(check("docs: a", &docs));
        assert!(check("test: a", &docs));
        assert!(!check("docs!: a", &docs));

        let code = "apps/kepler/src/main.rs";
        assert!(check("fix(cli): a", &[(code, SMALL), docs[2]]));
        assert!(!check(
            "fix(cli): a",
            &[(code, SMALL), ("sdk/src/lib.rs", 1)]
        ));
        assert!(!check("fix(cli): a", &[(code, u64::MAX), (code, 1)]));
        assert!(!check("fix(cli)!: a", &[(code, 1)]));
        assert!(!check("refactor(cli): a", &[(code, 1)]));
        for file in [
            "crates/sim/ecs/src/lib.rs",
            "xtask/src/rules.rs",
            "gates/budgets.json",
            ".github/workflows/ci.yml",
            ".cargo/config.toml",
            "rust-toolchain.toml",
            "crates/sim/clippy.toml",
        ] {
            assert!(!check("fix: a", &[(file, 1)]), "{file}");
        }
    }

    #[test]
    fn the_report_counts_each_kind_and_each_reviewer() {
        let review = |text: &str| {
            let mut pr = pr("feat: a", "", &[("OWNER", text)], &[CODE]);
            pr["number"] = json!(text.len());
            pr
        };
        let prs = [
            review("Review (gpt, low): P0 0, P1 1, P2 2, P3 0"),
            review("Review (gpt, low): P0 1, P1 0, P2 0, P3 0. More"),
            review("Review (opus, high): P0 0, P1 0, P2 0, P3 4"),
            pr("docs: a", "", &[], &[("docs/a.md", 1)]),
            pr("fix: a", "No review: a typo", &[], &[("src/a.rs", 1)]),
            pr("feat: b", "", &[], &[CODE]),
        ];
        let text = report(&prs, &mut |_| Ok(true));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 6 + 1 + 4 + 2, "{text}");
        assert_eq!(lines[0], "#7\texempt");
        assert!(lines[1].starts_with("#7\tno review\ta typo"));
        assert!(lines[2].starts_with("#7\tmissing\tno review comment"));
        assert_eq!(lines[3], "#41\treviewed\tgpt, low: P0 0, P1 1, P2 2, P3 0");
        assert!(text.contains("\nexempt: 1\nmissing: 1\nno review: 1\nreviewed: 3\n"));
        assert!(text.contains("\ngpt, low: 2 reviews, P0 1, P1 1, P2 2, P3 0\n"));
        assert!(text.ends_with("\nopus, high: 1 reviews, P0 0, P1 0, P2 0, P3 4\n"));
    }

    /// The record comes while CI runs, so the gate of a push can't check it. The status `review`
    /// starts the check, which sets its own status `review-record`. It never takes back `review`:
    /// that one may already have let the PR merge.
    #[test]
    fn the_status_review_checks_the_record() {
        let yml = include_str!("../../.github/workflows/review-record.yml");
        assert!(yml.contains("\non:\n  status:\n"), "{yml}");
        assert!(yml.contains("github.event.context == 'review'"), "{yml}");
        assert!(
            yml.contains(&format!("{NUMBER}=\"$n\" cargo xtask rules")),
            "{yml}"
        );
        assert!(!yml.contains("context=review "), "{yml}");
        assert!(!yml.contains("context=review\n"), "{yml}");
        // `pending` before anything that can fail, so that a crash never leaves it green.
        let at = |state: &str| {
            yml.find(&format!("state={state} -f context=review-record"))
                .unwrap_or_else(|| panic!("no {state}: {yml}"))
        };
        assert!(
            at("pending") < yml.find("actions/checkout").unwrap(),
            "{yml}"
        );
        assert!(at("pending") < at("failure") && at("failure") < at("success"));
        assert!(at("error") > at("success"), "{yml}");
        assert!(yml.contains("- if: failure() && steps.records.outcome != 'failure'"));
        // The PR's code never runs with a token that can write.
        assert!(
            yml.contains("ref: ${{ github.event.repository.default_branch }}"),
            "{yml}"
        );
    }
}
