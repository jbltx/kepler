//! How a change is described: the PR's title, and a change file for what users notice.
//!
//! The title becomes the title of the commit on `main`. The train can squash several PRs into one
//! commit, so titles alone would lose some of them. Change files don't: each PR brings its own, and
//! `knope` turns them into the changelog and the next version.

use std::path::Path;

use crate::{
    Result,
    run::{output, read},
};

/// The folder of the change files. `knope` has the name built in.
pub const FOLDER: &str = ".changeset/";

const TYPES: [&str; 11] = [
    "feat", "fix", "perf", "refactor", "test", "docs", "build", "ci", "chore", "style", "revert",
];

/// Whether users notice a change with this title. It must be a conventional commit:
/// `type(scope): what`, with a `!` before the colon if it breaks something.
fn is_noticed(title: &str) -> Result<bool> {
    let wrong = || {
        format!(
            "its title isn't like `fix(ecs): keep the row order`. Types: {}",
            TYPES.join(", ")
        )
    };
    let (start, what) = title.split_once(": ").ok_or_else(wrong)?;
    let breaks = start.ends_with('!');
    let start = start.strip_suffix('!').unwrap_or(start);
    let (kind, scope) = match start.split_once('(') {
        Some((kind, rest)) => (kind, rest.strip_suffix(')').ok_or_else(wrong)?),
        None => (start, "none"),
    };
    let is_scope = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if !TYPES.contains(&kind)
        || scope.is_empty()
        || !scope.chars().all(is_scope)
        || what.is_empty()
        || what.trim() != what
    {
        return Err(wrong());
    }
    Ok(breaks || ["feat", "fix", "perf"].contains(&kind))
}

/// Whether a PR with this title says enough about its change. `files` are all it touches, `added`
/// those that are new. The engine is what's in `crates`, so nothing else needs a change file.
pub fn judge(title: &str, files: &[String], added: &[String]) -> Result {
    let noticed = is_noticed(title)?;
    let engine = files.iter().any(|f| f.starts_with("crates/"));
    if noticed && engine && !added.iter().any(|f| is_change_file(f)) {
        return Err(format!("add a change file to `{FOLDER}`, see AGENTS.md"));
    }
    Ok(())
}

fn is_change_file(path: &str) -> bool {
    path.strip_prefix(FOLDER)
        .is_some_and(|name| name.ends_with(".md") && !name.contains('/'))
}

/// `knope` only reads these files at a release. That's too late to find a mistake.
pub fn check(problems: &mut Vec<String>) -> Result {
    let list = output(
        "git",
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
            "--",
            FOLDER,
        ],
    )?;
    // A deleted file stays listed until the commit.
    for file in list.split('\0').filter(|f| Path::new(f).is_file()) {
        if !is_change_file(file) {
            problems.push(format!("{file}: only change files, `<name>.md`, go here"));
        } else if !is_change(&read(file)?) {
            problems.push(format!(
                "{file}: it must be `---`, `default: major|minor|patch`, `---` and a `# ` title"
            ));
        }
    }
    Ok(())
}

fn is_change(text: &str) -> bool {
    let mut lines = text.lines();
    let mut next = || lines.next().unwrap_or_default();
    let head = next() == "---"
        && ["default: major", "default: minor", "default: patch"].contains(&next())
        && next() == "---";
    let title = lines.find(|l| !l.trim().is_empty()).unwrap_or_default();
    head && title
        .strip_prefix("# ")
        .is_some_and(|t| !t.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_is_a_conventional_commit() {
        for title in [
            "feat: a",
            "fix(ecs): a: b",
            "perf(sim-math)!: a",
            "docs!: a",
        ] {
            assert_eq!(is_noticed(title), Ok(true), "{title}");
        }
        for title in ["docs(plan): a", "chore: a", "test(math): Cover it"] {
            assert_eq!(is_noticed(title), Ok(false), "{title}");
        }
        for title in [
            "",
            "Fix the clock",
            "fix",
            "fix:",
            "fix: ",
            "fix:a",
            "fix : a",
            "Fix: a",
            "fix(): a",
            "fix(ecs: a",
            "fix(ecs) : a",
            "fix(E): a",
            "fix!(ecs): a",
            "fix!!: a",
            "fix:  a",
            "wip: a",
        ] {
            assert!(is_noticed(title).is_err(), "{title}");
        }
    }

    #[test]
    fn what_users_notice_needs_a_new_change_file() {
        let judge = |title: &str, files: &[&str], added: &[&str]| {
            let own = |all: &[&str]| all.iter().map(|&f| f.to_owned()).collect::<Vec<_>>();
            judge(title, &own(files), &own(added)).is_ok()
        };
        let (engine, note) = ("crates/sim/ecs/src/lib.rs", ".changeset/a.md");
        assert!(judge("feat: a", &[engine, note], &[note]));
        assert!(!judge("feat: a", &[engine], &[]));
        // Another PR's file, changed or deleted.
        assert!(!judge("fix: a", &[engine, note], &[]));
        assert!(!judge("fix: a", &[engine, "x/a.md"], &["x/a.md"]));
        assert!(!judge("refactor!: a", &[engine], &[]));
        assert!(judge("refactor: a", &[engine], &[]));
        assert!(judge("fix(train): a", &["xtask/src/train.rs"], &[]));
    }

    #[test]
    fn a_change_file_has_a_size_and_a_title() {
        assert!(is_change("---\ndefault: minor\n---\n\n# Worlds\n\nMore.\n"));
        for text in [
            "",
            "# Worlds",
            "---\ndefault: minor\n---\n",
            "---\ndefault: huge\n---\n# Worlds",
            "---\nkepler-ecs: minor\n---\n# Worlds",
            "---\ndefault: minor\n---\nWorlds\n# More",
            "---\ndefault: minor\n---\n# ",
        ] {
            assert!(!is_change(text), "{text}");
        }
    }
}
