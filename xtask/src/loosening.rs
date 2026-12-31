//! A change may tighten a gate, but not loosen it. A loosening needs the commit status
//! `gate-review` from a reviewer who didn't write the PR.
//!
//! On a PR, the check `loosening` decides that, apart from the gate: see `gate_review.rs`. A status
//! doesn't start a run of the gate, so the gate never asks. Here, `rules` tells somebody who works
//! on a branch early, against where the branch left `main`.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde_json::Value as Json;
use toml::{Table, Value as Toml};

use crate::{
    Result,
    baselines::{self, Better},
    genres, mutants,
    run::{bytes_in, output_in},
    unsafes,
};

/// Set by somebody who knows that a reviewer accepts the gate changes, so that `rules` passes.
const REVIEWED: &str = "KEPLER_GATE_REVIEWED";

const BUDGETS: &str = "gates/budgets.json";
const BASELINES: &str = "gates/baselines";
const GOLDEN: &str = "gates/golden";
/// Each line lets one place break a rule.
const LISTS: [&str; 4] = [
    "gates/rules/exceptions.txt",
    "crates/sim/equivalent-mutants.txt",
    crate::sanitizers::LEAKS,
    crate::frames::SLOWER,
];
/// The other gates in TOML. `rules` refuses a `clippy.toml` anywhere else.
const TOMLS: [&str; 3] = [
    "gates/rules/lints.toml",
    "gates/rules/deny.toml",
    "crates/sim/clippy.toml",
];

pub fn check(problems: &mut Vec<String>) -> Result {
    let env = |name: &str| std::env::var(name).ok();
    if let Some(why) = steps_aside(env(REVIEWED).as_deref(), env("GITHUB_ACTIONS").as_deref()) {
        println!("{why}");
        return Ok(());
    }
    let base = mutants::base()?;
    let files = Files {
        dir: Path::new("."),
        base: &base,
        head: None,
    };
    let found = loosened(&files)?;
    if !found.is_empty() {
        problems.extend(found);
        problems.push(format!(
            "These loosen a gate. Undo them, or ask a reviewer who didn't write the PR for the \
             status `gate-review`: the check `loosening` passes then. Set {REVIEWED}=1 to pass \
             here"
        ));
    }
    Ok(())
}

/// Why `rules` doesn't compare the gates here, if it doesn't.
fn steps_aside(reviewed: Option<&str>, actions: Option<&str>) -> Option<String> {
    if reviewed == Some("1") {
        return Some(format!(
            "{REVIEWED}=1: a reviewer accepted the gate changes"
        ));
    }
    // On a PR, the check `loosening` decides, and it reads `gate-review` whenever it comes. A gate
    // that failed here would wait for a rerun. On `main`, the change is already in.
    (actions == Some("true")).then(|| {
        "the check `loosening` compares the gates, see .github/workflows/loosening.yml".to_owned()
    })
}

/// The gate files that a finding of `loosened` names.
pub fn paths(found: &[String]) -> BTreeSet<&str> {
    found
        .iter()
        .map(|f| f.split_once(": ").map_or(f.as_str(), |(path, _)| path))
        .collect()
}

/// Each gate file as it was and as it is: `None` if it isn't there.
pub trait Versions {
    fn before(&self, path: &str) -> Result<Option<String>>;
    fn now(&self, path: &str) -> Result<Option<String>>;
    /// The files in a folder, before and now.
    fn list(&self, folder: &str) -> Result<BTreeSet<String>>;
}

/// The files at `base`, and at `head` or in the working tree.
pub struct Files<'a> {
    /// The checkout.
    pub dir: &'a Path,
    pub base: &'a str,
    pub head: Option<&'a str>,
}

/// A file at a commit, exactly: `None` if it isn't there.
fn at(dir: &Path, commit: &str, path: &str) -> Result<Option<String>> {
    let at = format!("{commit}:{path}");
    if output_in(dir, "git", &["cat-file", "-e", &at]).is_err() {
        return Ok(None);
    }
    // Exactly, as `output_in` drops the last line break.
    let bytes = bytes_in(dir, "git", &["show", &at])?;
    String::from_utf8(bytes)
        .map(Some)
        .map_err(|e| format!("{at}: {e}"))
}

impl Versions for Files<'_> {
    fn before(&self, path: &str) -> Result<Option<String>> {
        at(self.dir, self.base, path)
    }

    fn now(&self, path: &str) -> Result<Option<String>> {
        if let Some(head) = self.head {
            return at(self.dir, head, path);
        }
        match std::fs::read_to_string(self.dir.join(path)) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("can't read {path}: {e}")),
        }
    }

    fn list(&self, folder: &str) -> Result<BTreeSet<String>> {
        let git = |args: &[&str]| output_in(self.dir, "git", args);
        let before = git(&["ls-tree", "-r", "--name-only", self.base, "--", folder])?;
        let now = match self.head {
            Some(head) => git(&["ls-tree", "-r", "--name-only", head, "--", folder])?,
            None => git(&[
                "ls-files",
                "--cached",
                "--others",
                "--exclude-standard",
                "--",
                folder,
            ])?,
        };
        Ok(before
            .lines()
            .chain(now.lines())
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect())
    }
}

/// What loosened, one line each.
pub fn loosened(files: &impl Versions) -> Result<Vec<String>> {
    let mut found = vec![];
    let mut numbers = |path: &str, better: Option<Better>| -> Result {
        let before = json(path, files.before(path)?)?;
        let now = json(path, files.now(path)?)?;
        found.extend(worse(&before, &now, better).map(|w| format!("{path}: {w}")));
        Ok(())
    };
    numbers(BUDGETS, Some(Better::Lower))?;
    for path in files.list(BASELINES)? {
        let name = path
            .strip_prefix(&format!("{BASELINES}/"))
            .and_then(|n| n.strip_suffix(".json"));
        let gate = baselines::ALL.iter().find(|g| Some(g.name) == name);
        numbers(&path, gate.map(|g| g.better))?;
    }
    // A list that wasn't there is a new gate: nothing checked those places before.
    for path in LISTS {
        let Some(before) = files.before(path)? else {
            continue;
        };
        let added = new_lines(&before, &files.now(path)?.unwrap_or_default());
        found.extend(added.into_iter().map(|l| format!("{path}: new line: {l}")));
    }
    // The leaks of games in the engine: a new file or a higher count.
    if let Some(before) = files.before(genres::LEAKS)? {
        let now = genres::parse_leaks(&files.now(genres::LEAKS)?.unwrap_or_default())?;
        let more = genres::more(&genres::parse_leaks(&before)?, &now);
        found.extend(more.into_iter().map(|m| format!("{}: {m}", genres::LEAKS)));
    }
    // The same for this list.
    let path = unsafes::LIST;
    if let Some(before) = files.before(path)? {
        let now = unsafes::parse(&files.now(path)?.unwrap_or_default())?;
        let looser = unsafes::looser(&unsafes::parse(&before)?, &now);
        found.extend(looser.into_iter().map(|w| format!("{path}: {w}")));
    }
    for path in TOMLS {
        let before = toml(path, files.before(path)?)?;
        let now = toml(path, files.now(path)?)?;
        found.extend(
            looser_toml("", &before, &now)
                .into_iter()
                .map(|w| format!("{path}: {w}")),
        );
    }
    // The root's lints, which `rules` compares with lints.toml only in part.
    let lints = |text: Option<String>| -> Result<Table> {
        let all = toml("Cargo.toml", text)?;
        let workspace = all.get("workspace").and_then(Toml::as_table);
        let lints = workspace
            .and_then(|w| w.get("lints"))
            .and_then(Toml::as_table);
        Ok(lints.cloned().unwrap_or_default())
    };
    let (before, now) = (
        lints(files.before("Cargo.toml")?)?,
        lints(files.now("Cargo.toml")?)?,
    );
    found.extend(
        looser_toml("", &before, &now)
            .into_iter()
            .map(|w| format!("Cargo.toml: workspace.lints.{w}")),
    );
    for path in files.list(GOLDEN)? {
        if files.before(&path)? != files.now(&path)? {
            found.push(format!("{path}: changed"));
        }
    }
    Ok(found)
}

fn json(path: &str, text: Option<String>) -> Result<Json> {
    let Some(text) = text else {
        return Ok(Json::Null);
    };
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn toml(path: &str, text: Option<String>) -> Result<Table> {
    let Some(text) = text else {
        return Ok(Table::new());
    };
    text.parse().map_err(|e| format!("{path}: {e}"))
}

/// Every number in a JSON value, by its path of keys.
fn numbers(value: &Json, path: &str, all: &mut BTreeMap<String, f64>) {
    match value {
        Json::Number(n) => {
            all.insert(path.to_owned(), n.as_f64().unwrap_or(f64::NAN));
        }
        Json::Object(map) => {
            for (key, value) in map {
                let path = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                numbers(value, &path, all);
            }
        }
        _ => {}
    }
}

/// The numbers that got worse, or are gone. Without a direction, any change is worse. A new number
/// is fine: it's a new gate.
fn worse(before: &Json, now: &Json, better: Option<Better>) -> impl Iterator<Item = String> {
    let (mut old, mut new) = (BTreeMap::new(), BTreeMap::new());
    numbers(before, "", &mut old);
    numbers(now, "", &mut new);
    old.into_iter().filter_map(move |(key, old)| {
        let Some(&new) = new.get(&key) else {
            return Some(format!("{key}: {old} is gone"));
        };
        let is_worse = match better {
            Some(Better::Higher) => new < old,
            Some(Better::Lower) => new > old,
            None => new != old,
        };
        is_worse.then(|| format!("{key}: {old} to {new}"))
    })
}

/// The lines that are new, by what they allow: a new reason for the same place is fine.
pub fn new_lines(before: &str, now: &str) -> Vec<String> {
    let count = |text: &str| {
        let mut all = BTreeMap::<String, usize>::new();
        let lines = text
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'));
        for line in lines {
            let what = line.split_once(" # ").map_or(line, |(what, _)| what);
            *all.entry(what.trim().to_owned()).or_default() += 1;
        }
        all
    };
    let old = count(before);
    count(now)
        .into_iter()
        .filter(|(what, n)| *n > old.get(what).copied().unwrap_or_default())
        .map(|(what, _)| what)
        .collect()
}

/// How strict a lint or cargo-deny level is.
fn level(value: &Toml) -> Option<u8> {
    let level = match value {
        Toml::String(s) => s.as_str(),
        // A lint as `{ level = "deny", priority = -1 }`.
        Toml::Table(t) => t.get("level")?.as_str()?,
        _ => return None,
    };
    Some(match level {
        "allow" | "expect" => 0,
        "warn" => 1,
        "force-warn" => 2,
        "deny" => 3,
        "forbid" => 4,
        _ => return None,
    })
}

/// A list where each item forbids something: one that goes loosens it. In all other lists, such as
/// licenses or advisories that are allowed, a new item loosens it.
fn forbids(key: &str) -> bool {
    key == "deny" || key.starts_with("disallowed-")
}

/// What an item of a list is, so that a new reason for the same item is fine.
fn item(value: &Toml) -> String {
    let named = value
        .as_table()
        .and_then(|t| ["path", "id", "name"].iter().find_map(|k| t.get(*k)));
    format!("{:?}", named.unwrap_or(value))
}

/// A TOML value for a message.
fn show(value: &Toml) -> String {
    match value {
        Toml::String(s) => format!("{s:?}"),
        Toml::Integer(n) => n.to_string(),
        Toml::Float(n) => n.to_string(),
        Toml::Boolean(b) => b.to_string(),
        other => format!("{other:?}"),
    }
}

/// What got looser between two TOML tables. A level may only go up. A value that isn't a level
/// may not change at all, as this can't tell which way is stricter. A new key loosens, unless it
/// denies or forbids, or is a list.
fn looser_toml(path: &str, before: &Table, now: &Table) -> Vec<String> {
    let mut found = vec![];
    let keys: BTreeSet<&String> = before.keys().chain(now.keys()).collect();
    for key in keys {
        let at = if path.is_empty() {
            key.clone()
        } else {
            format!("{path}.{key}")
        };
        match (before.get(key), now.get(key)) {
            (old, new) if old.is_none_or(Toml::is_array) && new.is_none_or(Toml::is_array) => {
                let items = |list: Option<&Toml>| -> BTreeSet<String> {
                    let list = list.and_then(Toml::as_array).into_iter().flatten();
                    list.map(item).collect()
                };
                let (old, new) = (items(old), items(new));
                if forbids(key) {
                    found.extend(old.difference(&new).map(|i| format!("{at}: {i} is gone")));
                } else {
                    found.extend(new.difference(&old).map(|i| format!("{at}: {i} is new")));
                }
            }
            (Some(old), Some(new)) if level(old).is_some() && level(new).is_some() => {
                // A lint's priority decides which level wins, so it may not change either.
                let priority = |v: &Toml| v.as_table().and_then(|t| t.get("priority")).cloned();
                if level(new) < level(old) || priority(old) != priority(new) {
                    found.push(format!("{at}: {} to {}", show(old), show(new)));
                }
            }
            (None, Some(new)) if level(new).is_some_and(|l| l >= 3) => {}
            (old, Some(Toml::Table(new))) if old.is_none_or(Toml::is_table) => {
                let empty = Table::new();
                let old = old.and_then(Toml::as_table).unwrap_or(&empty);
                found.extend(looser_toml(&at, old, new));
            }
            (Some(old), Some(new)) if old == new => {}
            (Some(old), Some(new)) => found.push(format!("{at}: {} to {}", show(old), show(new))),
            (Some(old), None) => found.push(format!("{at}: {} is gone", show(old))),
            (None, Some(new)) => found.push(format!("{at}: {} is new", show(new))),
            (None, None) => {}
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Gate files before and now, by path.
    #[derive(Default)]
    struct Fake {
        before: BTreeMap<&'static str, String>,
        now: BTreeMap<&'static str, String>,
    }

    impl Versions for Fake {
        fn before(&self, path: &str) -> Result<Option<String>> {
            Ok(self.before.get(path).cloned())
        }

        fn now(&self, path: &str) -> Result<Option<String>> {
            Ok(self.now.get(path).cloned())
        }

        fn list(&self, folder: &str) -> Result<BTreeSet<String>> {
            let all = self.before.keys().chain(self.now.keys());
            Ok(all
                .filter(|p| p.starts_with(&format!("{folder}/")))
                .map(|p| (*p).to_owned())
                .collect())
        }
    }

    /// What loosened when one file goes from `before` to `now`.
    fn change(path: &'static str, before: &str, now: &str) -> Vec<String> {
        let mut fake = Fake::default();
        fake.before.insert(path, before.into());
        fake.now.insert(path, now.into());
        loosened(&fake).unwrap()
    }

    #[test]
    fn ci_leaves_it_to_the_check_loosening() {
        assert!(steps_aside(None, Some("true")).is_some());
        assert!(steps_aside(Some("1"), None).is_some());
        assert_eq!(steps_aside(None, None), None);
        assert_eq!(steps_aside(Some("0"), Some("false")), None);
    }

    #[test]
    fn names_the_files_of_the_findings() {
        let found = [
            "gates/golden/a.json: changed".to_owned(),
            "Cargo.toml: workspace.lints.rust.x: \"allow\" is new".to_owned(),
            "gates/golden/a.json: again".to_owned(),
        ];
        assert_eq!(
            paths(&found).into_iter().collect::<Vec<_>>(),
            ["Cargo.toml", "gates/golden/a.json"]
        );
    }

    #[test]
    fn a_baseline_may_not_drop() {
        let path = "gates/baselines/coverage.json";
        let found = change(path, r#"{"a": 90.5, "b": 80}"#, r#"{"a": 90.4, "c": 1}"#);
        assert_eq!(
            found,
            [
                "gates/baselines/coverage.json: a: 90.5 to 90.4",
                "gates/baselines/coverage.json: b: 80 is gone",
            ]
        );
        // A gate this doesn't know: any change.
        assert_eq!(
            change("gates/baselines/new.json", r#"{"a": 1}"#, r#"{"a": 2}"#).len(),
            1
        );
    }

    #[test]
    fn a_budget_may_not_grow() {
        let before = r#"{"gate": {"what": "PR gates", "seconds": 300}}"#;
        let found = change(
            BUDGETS,
            before,
            r#"{"gate": {"what": "Gates", "seconds": 301}}"#,
        );
        assert_eq!(found, ["gates/budgets.json: gate.seconds: 300 to 301"]);
    }

    #[test]
    fn an_exception_or_a_mutant_may_not_be_added() {
        for path in LISTS {
            let before = "# a comment\na.rs allow # why\n";
            let found = change(
                path,
                before,
                "# changed\na.rs allow # why not\na.rs allow # b\n",
            );
            assert_eq!(found, [format!("{path}: new line: a.rs allow")]);
            let mut first = Fake::default();
            first.now.insert(path, before.into());
            assert_eq!(loosened(&first).unwrap(), [] as [String; 0]);
        }
    }

    #[test]
    fn a_game_may_not_leak_more() {
        let path = genres::LEAKS;
        let before = "# Leaks.\ncrates/a.rs 2\ncrates/b.rs 1\n";
        // The PR adds a leak to a.rs and raises its count with it, and leaks into c.rs.
        let found = change(path, before, "# Leaks.\ncrates/a.rs 3\ncrates/c.rs 1\n");
        assert_eq!(
            found,
            [
                format!("{path}: crates/a.rs: 2 to 3"),
                format!("{path}: crates/c.rs: 0 to 1"),
            ]
        );
        assert_eq!(
            change(path, before, "# Fewer.\ncrates/a.rs 1\n"),
            [] as [String; 0]
        );
        let mut first = Fake::default();
        first.now.insert(path, before.into());
        assert_eq!(loosened(&first).unwrap(), [] as [String; 0]);
    }

    #[test]
    fn unsafe_may_not_get_more_room() {
        let path = unsafes::LIST;
        let before = "a.rs 2 miri # A.\n";
        assert_eq!(
            change(path, before, "a.rs 1 miri # Fewer.\n"),
            [] as [String; 0]
        );
        assert_eq!(
            change(path, before, "a.rs 3 miri # A.\nb.rs 1 review # B.\n"),
            [
                format!("{path}: a.rs: 2 to 3"),
                format!("{path}: b.rs is new")
            ]
        );
        let mut first = Fake::default();
        first.now.insert(path, before.into());
        assert_eq!(loosened(&first).unwrap(), [] as [String; 0]);
    }

    #[test]
    fn a_lint_may_not_be_relaxed() {
        let before = "[workspace.lints.rust]\nunused_must_use = \"deny\"\n\n[workspace.lints.clippy]\nall = { level = \"deny\", priority = -1 }\n";
        let path = "gates/rules/lints.toml";
        for (now, expected) in [
            (
                "[workspace.lints.rust]\nunused_must_use = \"warn\"\n\n[workspace.lints.clippy]\nall = { level = \"deny\", priority = -1 }\n",
                "workspace.lints.rust.unused_must_use: \"deny\" to \"warn\"",
            ),
            (
                "[workspace.lints.rust]\nunused_must_use = \"deny\"\n",
                "workspace.lints.clippy: ",
            ),
            (
                "[workspace.lints.rust]\nunused_must_use = \"deny\"\n\n[workspace.lints.clippy]\nall = { level = \"deny\", priority = 1 }\n",
                "workspace.lints.clippy.all",
            ),
            (
                "[workspace.lints.rust]\nunused_must_use = \"deny\"\nx = \"allow\"\n\n[workspace.lints.clippy]\nall = { level = \"deny\", priority = -1 }\n",
                "workspace.lints.rust.x: \"allow\" is new",
            ),
        ] {
            let found = change(path, before, now);
            assert_eq!(found.len(), 1, "{now}: {found:?}");
            assert!(
                found[0].starts_with(&format!("{path}: {expected}")),
                "{found:?}"
            );
        }
        // Also in the root's copy.
        let found = change(
            "Cargo.toml",
            before,
            "[workspace.lints.rust]\nunused_must_use = \"allow\"\n",
        );
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn clippy_may_not_allow_more() {
        let path = "crates/sim/clippy.toml";
        let before = "disallowed-types = [{ path = \"a::B\", reason = \"r\" }, { path = \"c::D\", reason = \"r\" }]\n";
        let found = change(
            path,
            before,
            "disallowed-types = [{ path = \"a::B\", reason = \"why\" }]\n",
        );
        assert_eq!(
            found,
            [format!(
                "{path}: disallowed-types: String(\"c::D\") is gone"
            )]
        );
        let found = change(
            path,
            before,
            &format!("{before}too-many-lines-threshold = 1000\n"),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(change(path, before, "").len(), 2);
    }

    #[test]
    fn deny_may_not_allow_more() {
        let path = "gates/rules/deny.toml";
        let before = "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\"] }]\n\n[sources]\nunknown-git = \"deny\"\n\n[advisories]\nignore = []\n";
        for (now, expected) in [
            (
                "[licenses]\nallow = [\"MIT\", \"GPL-3.0\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\"] }]\n\n[sources]\nunknown-git = \"deny\"\n\n[advisories]\nignore = []\n",
                "licenses.allow",
            ),
            (
                "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\", \"GPL-3.0\"] }]\n\n[sources]\nunknown-git = \"deny\"\n\n[advisories]\nignore = []\n",
                "licenses.exceptions",
            ),
            (
                "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\"] }]\n\n[sources]\nunknown-git = \"warn\"\n\n[advisories]\nignore = []\n",
                "sources.unknown-git",
            ),
            (
                "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\"] }]\n\n[sources]\nunknown-git = \"deny\"\n\n[advisories]\nignore = [{ id = \"RUSTSEC-1\", reason = \"r\" }]\n",
                "advisories.ignore",
            ),
            (
                "[licenses]\nallow = [\"MIT\"]\nexceptions = [{ crate = \"a\", allow = [\"OFL-1.1\"] }]\n\n[sources]\nunknown-git = \"deny\"\n\n[advisories]\nignore = []\n\n[bans]\nskip = [\"x\"]\n",
                "bans.skip",
            ),
        ] {
            let found = change(path, before, now);
            assert_eq!(found.len(), 1, "{now}: {found:?}");
            assert!(
                found[0].starts_with(&format!("{path}: {expected}: ")),
                "{found:?}"
            );
        }
    }

    #[test]
    fn a_golden_hash_may_not_change() {
        let path = "gates/golden/hashes.json";
        assert_eq!(
            change(path, "{\"a\": \"1\"}", "{\"a\": \"2\"}"),
            [format!("{path}: changed")]
        );
        let mut fake = Fake::default();
        fake.now.insert("gates/golden/new.json", "{}".into());
        assert_eq!(loosened(&fake).unwrap(), ["gates/golden/new.json: changed"]);
    }

    #[test]
    fn a_tighter_gate_passes() {
        let mut fake = Fake::default();
        for (path, before, now) in [
            (
                "gates/baselines/coverage.json",
                r#"{"a": 90}"#,
                r#"{"a": 91, "b": 50}"#,
            ),
            (
                BUDGETS,
                r#"{"gate": {"seconds": 300}}"#,
                r#"{"gate": {"seconds": 200}, "edit": {"seconds": 5}}"#,
            ),
            (
                LISTS[0],
                "a.rs allow # a\nb.rs allow # b\n",
                "a.rs allow # a better reason\n",
            ),
            (LISTS[1], "a.rs x # a\n", ""),
            (
                "gates/rules/lints.toml",
                "[workspace.lints.rust]\na = \"warn\"\n",
                "[workspace.lints.rust]\na = \"forbid\"\nb = \"deny\"\n",
            ),
            (
                "crates/sim/clippy.toml",
                "disallowed-types = [{ path = \"a::B\", reason = \"r\" }]\n",
                "disallowed-types = [{ path = \"a::B\", reason = \"s\" }, { path = \"c::D\", reason = \"r\" }]\ndisallowed-macros = [\"m\"]\n",
            ),
            (
                "gates/rules/deny.toml",
                "[licenses]\nallow = [\"MIT\", \"ISC\"]\n[sources]\nunknown-git = \"warn\"\n[advisories]\nignore = [{ id = \"RUSTSEC-1\", reason = \"r\" }]\n",
                "[licenses]\nallow = [\"MIT\"]\n[sources]\nunknown-git = \"deny\"\nunknown-registry = \"deny\"\n[advisories]\nignore = []\n",
            ),
            ("gates/golden/hashes.json", "{}", "{}"),
        ] {
            fake.before.insert(path, before.into());
            fake.now.insert(path, now.into());
        }
        assert_eq!(loosened(&fake).unwrap(), Vec::<String>::new());
    }
}
