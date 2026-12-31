//! The engine holds no game (decision 0012). Nothing in `crates/` or `apps/` may depend on a
//! package in `games/` or `blocks/`, read their files, or use a word that names one game or genre.
//!
//! Today's leaks are listed in `LEAKS`, as a count per file. That list may only shrink.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use proc_macro2::{TokenStream, TokenTree};
use toml::Value;

use crate::Result;

/// The words that name one game or genre, one per line.
pub const WORDS: &str = "gates/rules/genre-words.txt";
/// The leaks on `main`, one line per file with its count.
pub const LEAKS: &str = "gates/rules/genre-leaks.txt";
/// The folders that hold games and their parts.
const GAMES: [&str; 2] = ["games", "blocks"];

/// Says why a leak is one, after what was found.
const WHY: &str = "the engine holds no game (decision 0012): make it a block in `blocks/`, or say \
                   it in general words";

/// One leak, at a line of a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Leak {
    pub line: usize,
    /// How `exceptions.txt` names it, after the file.
    pub code: String,
    pub text: String,
}

/// The words of the list, each as its parts: `first-person` is `["first", "person"]`.
pub fn parse_words(list: &str) -> Vec<Vec<String>> {
    list.lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| !line.is_empty())
        .map(|word| parts(word).into_iter().map(|(_, part)| part).collect())
        .collect()
}

/// The parts of the words of a text, in lower case, with their lines. `_`, `-`, a change from
/// lower to upper case and one between letters and digits end a part: `HeroState`,
/// `hero_state` and `kepler-hero` all have `hero`.
fn parts(text: &str) -> Vec<(usize, String)> {
    let mut found = vec![];
    let mut line = 1;
    let mut part = String::new();
    let chars: Vec<char> = text.chars().collect();
    for (at, &c) in chars.iter().enumerate() {
        if c.is_alphanumeric() {
            let before = at.checked_sub(1).map(|at| chars[at]);
            let next = chars.get(at + 1);
            let ends = before.is_some_and(|b| {
                (b.is_lowercase() && c.is_uppercase())
                    || (b.is_uppercase()
                        && c.is_uppercase()
                        && next.is_some_and(|n| n.is_lowercase()))
                    || (b.is_ascii_digit() != c.is_ascii_digit())
            });
            if ends && !part.is_empty() {
                found.push((line, std::mem::take(&mut part)));
            }
            part.extend(c.to_lowercase());
        } else if !part.is_empty() {
            found.push((line, std::mem::take(&mut part)));
        }
        if c == '\n' {
            line += 1;
        }
    }
    if !part.is_empty() {
        found.push((line, part));
    }
    found
}

/// The words of the list in a text, with their lines. A plural counts too.
pub fn words_in(text: &str, words: &[Vec<String>]) -> Vec<(usize, String)> {
    let parts = parts(text);
    let mut found = vec![];
    for at in 0..parts.len() {
        for word in words {
            let Some(window) = parts.get(at..at + word.len()) else {
                continue;
            };
            let last = word.len() - 1;
            let matches = window
                .iter()
                .zip(word)
                .enumerate()
                .all(|(i, ((_, got), want))| {
                    got == want
                        || i == last
                            && got
                                .strip_prefix(want.as_str())
                                .is_some_and(|rest| rest == "s" || rest == "es")
                });
            if matches {
                found.push((window[0].0, word.join("-")));
            }
        }
    }
    found
}

/// Whether a path, from the root of the repository, is in a folder of games.
fn in_games(path: &Path) -> bool {
    path.components()
        .next()
        .is_some_and(|first| GAMES.iter().any(|g| first.as_os_str() == *g))
}

/// A path without `.` and `..`, as far as it can go.
fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// What a manifest needs to know about the others.
#[derive(Default)]
pub struct Packages {
    /// The names of the packages in `games/` and `blocks/`.
    pub games: BTreeSet<String>,
    /// The dependencies of the root `Cargo.toml` that `workspace = true` takes: name and path.
    pub workspace: BTreeMap<String, PathBuf>,
}

impl Packages {
    /// From the root manifest, and the manifests in `games/` and `blocks/` with their paths.
    pub fn new(root: &str, games: &[(PathBuf, String)]) -> Result<Self> {
        let mut packages = Self::default();
        let root: Value = toml::from_str(root).map_err(|e| format!("Cargo.toml: {e}"))?;
        let deps = root.get("workspace").and_then(|w| w.get("dependencies"));
        for (name, dep) in deps.and_then(Value::as_table).into_iter().flatten() {
            if let Some(path) = dep.get("path").and_then(Value::as_str) {
                packages
                    .workspace
                    .insert(name.clone(), normal(Path::new(path)));
            }
        }
        for (file, text) in games {
            let manifest: Value =
                toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
            let name = manifest.get("package").and_then(|p| p.get("name"));
            if let Some(name) = name.and_then(Value::as_str) {
                packages.games.insert(name.to_owned());
            }
        }
        Ok(packages)
    }

    /// The dependencies of a manifest on a game or a block.
    pub fn leaks(&self, file: &Path, text: &str) -> Result<Vec<Leak>> {
        let manifest: Value =
            toml::from_str(text).map_err(|e| format!("{}: {e}", file.display()))?;
        let folder = file.parent().unwrap_or(Path::new(""));
        let mut tables = vec![&manifest];
        let targets = manifest.get("target").and_then(Value::as_table);
        tables.extend(targets.into_iter().flat_map(|t| t.values()));
        let mut found = vec![];
        for table in tables {
            for kind in [
                "dependencies",
                "dev-dependencies",
                "dev_dependencies",
                "build-dependencies",
                "build_dependencies",
            ] {
                let deps = table.get(kind).and_then(Value::as_table);
                for (key, dep) in deps.into_iter().flatten() {
                    let name = dep.get("package").and_then(Value::as_str).unwrap_or(key);
                    let path = match dep.get("path").and_then(Value::as_str) {
                        Some(path) => Some(normal(&folder.join(path))),
                        None if dep.get("workspace").and_then(Value::as_bool) == Some(true) => {
                            self.workspace.get(key).cloned()
                        }
                        None => None,
                    };
                    if self.games.contains(name) || path.as_deref().is_some_and(in_games) {
                        let kind = match kind.split(['-', '_']).next() {
                            Some("dev") => "dev-dependency",
                            Some("build") => "build-dependency",
                            _ => "dependency",
                        };
                        found.push(Leak {
                            line: line_of(text, key),
                            code: format!("game-dependency {name}"),
                            text: format!(
                                "a {kind} on `{name}`, a package of `games/` or `blocks/`: {WHY}"
                            ),
                        });
                    }
                }
            }
        }
        found.sort_by_key(|leak| leak.line);
        Ok(found)
    }
}

/// The line where a key of a manifest starts, or 1.
fn line_of(text: &str, key: &str) -> usize {
    text.lines()
        .position(|line| {
            line.trim_start()
                .strip_prefix(key)
                .is_some_and(|rest| rest.trim_start().starts_with(['=', '.']))
        })
        .map_or(1, |at| at + 1)
}

/// The places where a source file reads the files of games: a string that goes up out of the
/// crate into `games/` or `blocks/`, as `include_str!` or `CARGO_MANIFEST_DIR` joined with it do.
pub fn reads(text: &str) -> Result<Vec<Leak>> {
    let tokens: TokenStream = text.parse().map_err(|e| format!("not Rust: {e}"))?;
    let mut found = vec![];
    strings(tokens, &mut found);
    Ok(found)
}

fn strings(tokens: TokenStream, found: &mut Vec<Leak>) {
    for token in tokens {
        match token {
            TokenTree::Group(group) => strings(group.stream(), found),
            TokenTree::Literal(literal) => {
                let text = literal.to_string();
                let (Some(start), Some(end)) = (text.find('"'), text.rfind('"')) else {
                    continue;
                };
                let Some(inside) = text.get(start + 1..end) else {
                    continue;
                };
                if goes_to_games(inside) {
                    found.push(Leak {
                        line: literal.span().start().line,
                        code: "game-file".into(),
                        text: format!("`{inside}` reads the files of a game or block: {WHY}"),
                    });
                }
            }
            _ => {}
        }
    }
}

/// `../../games/arena` and `../blocks` do. `blocks/fire` doesn't: it's a folder of a project.
fn goes_to_games(path: &str) -> bool {
    let mut rest = path.trim_start_matches("./");
    let mut up = false;
    while let Some(next) = rest.strip_prefix("../") {
        rest = next.trim_start_matches("./");
        up = true;
    }
    up && GAMES.iter().any(|game| {
        rest.strip_prefix(game)
            .is_some_and(|after| after.is_empty() || after.starts_with('/'))
    })
}

/// The leaks of a text file in `crates/` or `apps/`: the words, and in Rust the files it reads.
pub fn in_file(file: &Path, text: &str, words: &[Vec<String>]) -> Result<Vec<Leak>> {
    let mut found: Vec<Leak> = words_in(text, words)
        .into_iter()
        .map(|(line, word)| Leak {
            line,
            code: format!("genre {word}"),
            text: format!("`{word}` names one game or genre: {WHY}"),
        })
        .collect();
    if file.extension().is_some_and(|e| e == "rs") {
        found.extend(reads(text).map_err(|e| format!("{}: {e}", file.display()))?);
    }
    found.sort_by_key(|leak| leak.line);
    Ok(found)
}

/// The list of leaks: count by file.
pub fn parse_leaks(list: &str) -> Result<BTreeMap<PathBuf, usize>> {
    let mut all = BTreeMap::new();
    for line in list
        .lines()
        .filter(|l| !l.starts_with('#') && !l.trim().is_empty())
    {
        let (file, count) = line
            .rsplit_once(' ')
            .ok_or_else(|| format!("{LEAKS}: not `file count`: {line}"))?;
        let count = count
            .parse()
            .map_err(|_| format!("{LEAKS}: not a count: {line}"))?;
        if all.insert(PathBuf::from(file), count).is_some() {
            return Err(format!("{LEAKS}: twice: {file}"));
        }
    }
    Ok(all)
}

/// The list as its file holds it, after the comment at its top.
pub fn show_leaks(comment: &str, counts: &BTreeMap<PathBuf, usize>) -> String {
    let mut text = comment.to_owned();
    for (file, count) in counts.iter().filter(|(_, count)| **count > 0) {
        text.push_str(&format!("{} {count}\n", file.display()));
    }
    text
}

/// The comment at the top of the list.
pub fn comment(list: &str) -> String {
    list.lines()
        .take_while(|l| l.starts_with('#'))
        .map(|l| format!("{l}\n"))
        .collect()
}

/// Compares the leaks found with the list. A file with more than the list allows fails, with each
/// of its leaks. Gives the problems, and the counts the list should have when they got lower.
pub fn compare(
    found: &BTreeMap<PathBuf, Vec<Leak>>,
    allowed: &BTreeMap<PathBuf, usize>,
) -> (Vec<String>, Option<BTreeMap<PathBuf, usize>>) {
    let mut problems = vec![];
    let mut counts = BTreeMap::new();
    for (file, leaks) in found.iter().filter(|(_, leaks)| !leaks.is_empty()) {
        let allows = allowed.get(file).copied().unwrap_or_default();
        if leaks.len() > allows {
            for leak in leaks {
                problems.push(format!(
                    "{}:{}: {} ({LEAKS} allows {allows} in this file, it has {})",
                    file.display(),
                    leak.line,
                    leak.text,
                    leaks.len()
                ));
            }
        }
        let count = leaks.len().min(allows);
        if count > 0 {
            counts.insert(file.clone(), count);
        }
    }
    let lower = counts
        != allowed
            .iter()
            .filter(|(_, n)| **n > 0)
            .map(|(f, n)| (f.clone(), *n))
            .collect();
    (problems, lower.then_some(counts))
}

/// The files of a tree, as the check reads them.
pub struct Tree<'a> {
    pub packages: &'a Packages,
    /// The manifests in `crates/` and `apps/`.
    pub manifests: &'a [(PathBuf, String)],
    /// The text files in `crates/` and `apps/`, manifests included.
    pub files: &'a [(PathBuf, String)],
    pub words: &'a [Vec<String>],
}

impl Tree<'_> {
    /// The leaks by file, without those that `excepted` takes.
    pub fn leaks(
        &self,
        mut excepted: impl FnMut(&Path, &str) -> bool,
    ) -> Result<BTreeMap<PathBuf, Vec<Leak>>> {
        let mut all: BTreeMap<PathBuf, Vec<Leak>> = BTreeMap::new();
        for (file, text) in self.manifests {
            all.entry(file.clone())
                .or_default()
                .extend(self.packages.leaks(file, text)?);
        }
        for (file, text) in self.files {
            all.entry(file.clone())
                .or_default()
                .extend(in_file(file, text, self.words)?);
        }
        for (file, leaks) in &mut all {
            leaks.retain(|leak| !excepted(file, &leak.code));
            leaks.sort_by_key(|leak| leak.line);
        }
        Ok(all)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words() -> Vec<Vec<String>> {
        parse_words("# A comment\narena\nhero # one\ngoblin\nmana\nfirst-person\n\n")
    }

    #[test]
    fn finds_whole_words_in_any_case() {
        let text = "let hero_hp = 1;\nstruct HeroState;\n// A GOBLIN\nkepler-arena\nfirstPerson\n\
                    heroes goblins\nFirst person";
        assert_eq!(
            words_in(text, &words()),
            [
                (1, "hero".to_owned()),
                (2, "hero".into()),
                (3, "goblin".into()),
                (4, "arena".into()),
                (5, "first-person".into()),
                (6, "hero".into()),
                (6, "goblin".into()),
                (7, "first-person".into()),
            ]
        );
        for text in [
            "manager",
            "heron",
            "superheroic",
            "arenaceous",
            "first",
            "first, the person",
            "MANAGE",
        ] {
            assert_eq!(words_in(text, &words()), [], "{text}");
        }
    }

    #[test]
    fn finds_paths_that_reach_games() {
        for path in [
            "../../../games/arena",
            "../blocks",
            "./../games/duel/src/x.rs",
            "../../blocks/lava/KB.md",
        ] {
            assert!(goes_to_games(path), "{path}");
        }
        for path in [
            "blocks/fire/KB.md",
            "games",
            "blocks",
            "../crates/blocks",
            "../gamesx",
        ] {
            assert!(!goes_to_games(path), "{path}");
        }
        let text = "const A: &str = include_str!(\"../../games/arena/a.json\");\nfn f() {\n    \
                    Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(r#\"../../blocks/lava\"#);\n}\n";
        let lines: Vec<_> = reads(text).unwrap().iter().map(|l| l.line).collect();
        assert_eq!(lines, [1, 3]);
    }

    fn packages() -> Packages {
        let root = "[workspace.dependencies]\nkepler-arena = { path = \"games/arena\" }\n\
                    kepler-ecs = { path = \"crates/sim/ecs\" }\n";
        let arena = "[package]\nname = \"kepler-arena\"\n";
        Packages::new(
            root,
            &[(PathBuf::from("games/arena/Cargo.toml"), arena.into())],
        )
        .unwrap()
    }

    #[test]
    fn finds_a_dependency_on_a_game() {
        let manifest = "[package]\nname = \"fake\"\n\n[dependencies]\nkepler-ecs = { workspace = \
                        true }\n\n[target.'cfg(unix)'.dev-dependencies]\nlava = { path = \
                        \"../../../blocks/lava\" }\n\n[build-dependencies]\nk = { package = \
                        \"kepler-arena\", version = \"1\" }\n";
        let file = Path::new("crates/net/fake/Cargo.toml");
        let found = packages().leaks(file, manifest).unwrap();
        let found: Vec<_> = found.iter().map(|l| (l.line, l.code.as_str())).collect();
        assert_eq!(
            found,
            [
                (8, "game-dependency lava"),
                (11, "game-dependency kepler-arena")
            ]
        );
        let clean = "[dependencies]\nkepler-ecs = { workspace = true }\nserde = \"1\"\n";
        assert_eq!(packages().leaks(file, clean).unwrap(), []);
    }

    #[test]
    fn the_list_only_shrinks() {
        let list = "# Leaks.\ncrates/a.rs 2\ncrates/b.rs 1\n";
        let allowed = parse_leaks(list).unwrap();
        let leak = |line| Leak {
            line,
            code: "genre hero".into(),
            text: "`hero` names one game or genre".into(),
        };
        let found = |a: usize, b: usize| {
            BTreeMap::from([
                (PathBuf::from("crates/a.rs"), (1..=a).map(leak).collect()),
                (
                    PathBuf::from("crates/b.rs"),
                    (1..=b).map(leak).collect::<Vec<_>>(),
                ),
            ])
        };
        assert_eq!(compare(&found(2, 1), &allowed), (vec![], None));
        let (problems, lower) = compare(&found(1, 0), &allowed);
        assert_eq!(problems, Vec::<String>::new());
        let lower = lower.unwrap();
        assert_eq!(
            show_leaks(&comment(list), &lower),
            "# Leaks.\ncrates/a.rs 1\n"
        );
        let (problems, _) = compare(&found(3, 1), &allowed);
        assert_eq!(problems.len(), 3);
        assert!(
            problems[0].starts_with("crates/a.rs:1: `hero`"),
            "{}",
            problems[0]
        );
        assert!(problems[0].ends_with("allows 2 in this file, it has 3)"));
        assert!(parse_leaks("a.rs x").is_err() && parse_leaks("a.rs 1\na.rs 2").is_err());
    }
}

#[cfg(test)]
mod planted {
    use super::*;

    /// A fake crate with a dev-dependency on a game and a word of one fails, and says why.
    #[test]
    fn a_fake_crate_that_holds_a_game_fails() {
        let root = "[workspace.dependencies]\nkepler-arena = { path = \"games/arena\" }\n";
        let arena = (
            PathBuf::from("games/arena/Cargo.toml"),
            "[package]\nname = \"kepler-arena\"\n".to_owned(),
        );
        let packages = Packages::new(root, &[arena]).unwrap();
        let manifest = (
            PathBuf::from("crates/fake/Cargo.toml"),
            "[package]\nname = \"fake\"\n\n[dev-dependencies]\nkepler-arena = { workspace = \
             true }\n"
                .to_owned(),
        );
        let source = (
            PathBuf::from("crates/fake/src/lib.rs"),
            "//! Moves things.\n\npub fn step() {\n    let goblin = 1;\n}\n".to_owned(),
        );
        let words = parse_words(include_str!("../../gates/rules/genre-words.txt"));
        let tree = Tree {
            packages: &packages,
            manifests: std::slice::from_ref(&manifest),
            files: &[manifest.clone(), source],
            words: &words,
        };
        let found = tree.leaks(|_, _| false).unwrap();
        let (problems, lower) = compare(&found, &BTreeMap::new());
        // A new leak isn't fewer leaks.
        assert_eq!(lower, None);
        assert_eq!(
            problems,
            [
                format!(
                    "crates/fake/Cargo.toml:5: a dev-dependency on `kepler-arena`, a package of \
                     `games/` or `blocks/`: {WHY} ({LEAKS} allows 0 in this file, it has 2)"
                ),
                format!(
                    "crates/fake/Cargo.toml:5: `arena` names one game or genre: {WHY} ({LEAKS} \
                     allows 0 in this file, it has 2)"
                ),
                format!(
                    "crates/fake/src/lib.rs:4: `goblin` names one game or genre: {WHY} ({LEAKS} \
                     allows 0 in this file, it has 1)"
                ),
            ]
        );
        // A reviewed exception takes one.
        let found = tree.leaks(|_, code| code == "genre goblin").unwrap();
        assert_eq!(compare(&found, &BTreeMap::new()).0.len(), 2);
    }
}
