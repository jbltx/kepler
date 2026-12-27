//! The record that somebody reviewed a PR, or the reason why nobody did.
//!
//! The status `review` says that the coordinator is done with a PR. It doesn't say what the review
//! found, or that there was one. So the train also wants one of these:
//! - a comment that starts with `Review round`, with each finding marked `[P0]` to `[P3]`, or the
//!   words `No findings`
//! - a line `No review: <reason>` in the description, for a change that `can_skip` lets through

use serde_json::Value;

use crate::Result;

/// The most lines that a fix without a review changes, without its docs and tests.
const SMALL: u64 = 20;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Record {
    #[default]
    Missing,
    Review,
    /// There was none, and the description says why.
    Excuse,
}

/// What the comments and the description of a PR say. `trusted` are the accounts whose reviews
/// count: anybody can comment in a public repository.
pub fn record(comments: &[&Value], trusted: &[&str], description: &str) -> Record {
    let is_review = |comment: &&Value| {
        let who = comment["user"]["login"].as_str().unwrap_or_default();
        trusted.contains(&who) && comment["body"].as_str().is_some_and(is_review)
    };
    if comments.iter().any(is_review) {
        Record::Review
    } else if has_excuse(description) {
        Record::Excuse
    } else {
        Record::Missing
    }
}

fn is_review(text: &str) -> bool {
    text.starts_with("Review round")
        && (["[P0]", "[P1]", "[P2]", "[P3]"]
            .iter()
            .any(|mark| text.contains(mark))
            || text.to_lowercase().contains("no findings"))
}

fn has_excuse(description: &str) -> bool {
    description
        .lines()
        .filter_map(|line| line.strip_prefix("No review:"))
        .any(|reason| !reason.trim().is_empty())
}

/// Whether a change can merge without a review: only docs and tests, or a small fix outside the
/// simulation. `files` are those that the PR changes, with the number of changed lines.
pub fn can_skip(title: &str, files: &[(String, u64)]) -> Result {
    let start = title.split(':').next().unwrap_or_default();
    if start.ends_with('!') {
        return Err("it breaks something, so it needs a review".into());
    }
    let mut code = files.iter().filter(|(file, _)| !is_docs_or_test(file));
    let Some((first, _)) = code.clone().next() else {
        return Ok(());
    };
    if start.split('(').next() != Some("fix") {
        return Err(format!(
            "{first} isn't docs or a test, so it needs a review"
        ));
    }
    if let Some((file, _)) = code
        .clone()
        .find(|(file, _)| file.starts_with("crates/sim/") || crate::train::is_protected(file))
    {
        return Err(format!("{file} always needs a review"));
    }
    let lines = code.try_fold(0_u64, |sum, (_, lines)| sum.checked_add(*lines));
    if lines.is_none_or(|lines| lines > SMALL) {
        return Err(format!(
            "it changes more than {SMALL} lines of code, so it needs a review"
        ));
    }
    Ok(())
}

fn is_docs_or_test(file: &str) -> bool {
    let mut parts = file.split('/');
    file.starts_with("docs/")
        || std::path::Path::new(file)
            .extension()
            .is_some_and(|e| e == "md")
        || parts.any(|part| part == "tests" || part == "tests.rs")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn comment(who: &str, body: &str) -> Value {
        json!({ "user": { "login": who }, "body": body })
    }

    #[test]
    fn a_review_lists_its_findings_or_says_there_are_none() {
        for body in [
            "Review round 1, by `codex review`.\n\n- [P2] Close the file",
            "Review round 2\n\nNo findings.",
        ] {
            let found = record(&[&comment("owner", body)], &["owner"], "");
            assert_eq!(found, Record::Review, "{body}");
        }
        for body in [
            "Review round 1, by `codex review`.",
            "Fixed the [P2] from the review",
            "No findings.",
            "",
        ] {
            let found = record(&[&comment("owner", body)], &["owner"], "");
            assert_eq!(found, Record::Missing, "{body}");
        }
    }

    #[test]
    fn the_review_of_a_stranger_does_not_count() {
        let body = "Review round 1. No findings.";
        let stranger = comment("stranger", body);
        let trusted = ["owner", "coordinator"];
        assert_eq!(record(&[&stranger], &trusted, ""), Record::Missing);
        // An account that is gone has no name.
        let gone = json!({ "user": null, "body": body });
        assert_eq!(record(&[&gone], &trusted, ""), Record::Missing);
        let own = comment("coordinator", body);
        assert_eq!(record(&[&stranger, &own], &trusted, ""), Record::Review);
    }

    #[test]
    fn an_excuse_has_a_reason() {
        let found = |text| record(&[], &[], text);
        assert_eq!(found("Docs.\r\n\r\nNo review: only a typo"), Record::Excuse);
        for text in ["", "No review:", "No review:  \r\nMore", "Has No review: x"] {
            assert_eq!(found(text), Record::Missing, "{text}");
        }
        // A review says more than an excuse.
        let review = comment("a", "Review round 1. No findings.");
        assert_eq!(record(&[&review], &["a"], "No review: x"), Record::Review);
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
        assert!(check("feat: a", &docs));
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
        assert!(!check("fix: a", &[("crates/sim/ecs/src/lib.rs", 1)]));
        assert!(!check("fix: a", &[("xtask/src/train.rs", 1)]));
    }
}
