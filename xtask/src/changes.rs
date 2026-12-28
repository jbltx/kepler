//! How a change is described: the PR's title, and a change file for what users notice.
//!
//! The title becomes the title of the commit on `main`. Change files say what users notice: each PR
//! brings its own, and `knope` turns them into the changelog and the next version.

use std::{io::ErrorKind, path::Path};

use crate::{
    Result,
    run::{output, read},
};

/// Set by CI on a PR: its title. The rules then check it against what the PR changes.
const TITLE: &str = "KEPLER_PR_TITLE";
/// Set by CI: what the PR is compared with, such as `HEAD^1`.
const BASE: &str = "KEPLER_DIFF_BASE";
/// Set by CI on a PR: its description, for the PRs it says it depends on.
const BODY: &str = "KEPLER_PR_BODY";

/// The folder of the change files. `knope` has the name built in.
pub const FOLDER: &str = ".changeset/";

const TYPES: [&str; 11] = [
    "feat", "fix", "perf", "refactor", "test", "docs", "build", "ci", "chore", "style", "revert",
];

/// Whether users notice a change with this title. It must be a conventional commit:
/// `type(scope): what`, with a `!` before the colon if it breaks something.
pub fn is_noticed(title: &str) -> Result<bool> {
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
/// those that are new, both without what comes from other PRs. The engine is what's in `crates`, so
/// nothing else needs a change file.
pub fn judge(title: &str, files: &[String], added: &[String]) -> Result {
    let noticed = is_noticed(title)?;
    let engine = files.iter().any(|f| f.starts_with("crates/"));
    if noticed && engine && !added.iter().any(|f| is_change_file(f)) {
        return Err(format!(
            "add a change file of its own to `{FOLDER}`, see AGENTS.md"
        ));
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
    for file in list.split('\0').filter(|f| !f.is_empty()) {
        if let Some(what) = problem(Path::new("."), file)? {
            problems.push(format!("{file}: {what}"));
        }
    }
    let title = std::env::var(TITLE).unwrap_or_default();
    if title.is_empty() {
        return Ok(());
    }
    let base = std::env::var(BASE).unwrap_or_else(|_| "HEAD^1".into());
    let diff = |filter: &str| -> Result<Vec<String>> {
        let args = ["diff", "--name-only", "--no-renames", filter, &base, "HEAD"];
        Ok(output("git", &args)?.lines().map(str::to_owned).collect())
    };
    // A stacked PR holds the change files of the PRs below it. Those aren't its own.
    let below = dependencies(&std::env::var(BODY).unwrap_or_default())?;
    let added = own(diff("--diff-filter=A")?, |file| {
        below.iter().any(|tree| has(tree, file))
    });
    if let Err(why) = judge(&title, &diff("--diff-filter=ACDMRT")?, &added) {
        problems.push(format!("the PR: {why}"));
    }
    Ok(())
}

/// The files added that no PR below has.
fn own(added: Vec<String>, below_has: impl Fn(&str) -> bool) -> Vec<String> {
    added.into_iter().filter(|f| !below_has(f)).collect()
}

/// The last commits of the PRs that this one depends on, fetched from GitHub.
fn dependencies(body: &str) -> Result<Vec<String>> {
    crate::update::needs(body)
        .into_iter()
        .map(|number| {
            let local = format!("refs/kepler/below/{number}");
            let refspec = format!("+refs/pull/{number}/head:{local}");
            output(
                "git",
                &["fetch", "--quiet", "--depth=1", "origin", &refspec],
            )?;
            output("git", &["rev-parse", &local])
        })
        .collect()
}

fn has(commit: &str, file: &str) -> bool {
    output("git", &["cat-file", "-e", &format!("{commit}:{file}")]).is_ok()
}

/// What's wrong with a file that git lists in the folder.
fn problem(root: &Path, file: &str) -> Result<Option<&'static str>> {
    let path = root.join(file);
    // A PR counts a link as a change file too, so don't follow it.
    let is_file = match path.symlink_metadata() {
        Ok(data) => data.is_file(),
        // A deleted file stays listed until the commit.
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Err(e) => return Err(format!("can't read {file}: {e}")),
    };
    Ok(if !is_file || !is_change_file(file) {
        Some("only change files, `<name>.md`, go here")
    } else if !is_change(&read(path)?) {
        Some("it must be `---`, `default: major|minor|patch`, `---` and a `# ` title")
    } else {
        None
    })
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
    fn a_stacked_pr_needs_a_change_file_of_its_own() {
        let added = vec![".changeset/below.md".to_owned(), "crates/a.rs".to_owned()];
        let below = |file: &str| file == ".changeset/below.md";
        let own = own(added, below);
        assert_eq!(own, ["crates/a.rs"]);
        assert!(judge("fix: a", &own, &own).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn only_a_deleted_file_is_skipped() {
        let root = std::env::temp_dir().join(format!("kepler-changes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join(FOLDER);
        std::fs::create_dir_all(folder.join("folder.md")).unwrap();
        std::fs::write(folder.join("good.md"), "---\ndefault: patch\n---\n# A").unwrap();
        std::fs::write(folder.join("bad.md"), "A").unwrap();
        std::os::unix::fs::symlink("nowhere", folder.join("dangling.md")).unwrap();
        std::os::unix::fs::symlink("good.md", folder.join("link.md")).unwrap();
        let found = ["good", "deleted", "bad", "dangling", "link", "folder"]
            .map(|name| problem(&root, &format!("{FOLDER}{name}.md")).map(|p| p.is_some()));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(found, [false, false, true, true, true, true].map(Ok));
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
