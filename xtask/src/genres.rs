//! The engine holds no game (decision 0012). Nothing in `crates/` or `apps/` may depend on a
//! package in `games/` or `blocks/`, read their files, or use a word that names one game or genre.
//!
//! Today's leaks are listed in `LEAKS`, as a count per file. That list may only shrink.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use proc_macro2::{TokenStream, TokenTree};
use toml::{Value, de::DeTable};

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
        .map(|word| parts(word).into_iter().map(|part| part.text).collect())
        .collect()
}

/// A part of a word of a text.
struct Part {
    line: usize,
    /// In lower case.
    text: String,
    /// Which word of the text it is in: a word is a run of letters and digits.
    word: usize,
}

/// The parts of the words of a text, with their lines. `_`, `-`, a change from lower to upper
/// case and one between letters and digits end a part: `HeroState`, `hero_state` and
/// `kepler-hero` all have `hero`.
fn parts(text: &str) -> Vec<Part> {
    let mut found = vec![];
    let (mut line, mut word) = (1, 0);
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
                let text = std::mem::take(&mut part);
                found.push(Part { line, text, word });
            }
            part.extend(c.to_lowercase());
        } else if !part.is_empty() {
            let text = std::mem::take(&mut part);
            found.push(Part { line, text, word });
            word += 1;
        }
        if c == '\n' {
            line += 1;
        }
    }
    if !part.is_empty() {
        found.push(Part {
            line,
            text: part,
            word,
        });
    }
    found
}

/// Whether a part is a word of the list, or its plural.
fn same(got: &str, want: &str, plural: bool) -> bool {
    got == want
        || plural
            && got
                .strip_prefix(want)
                .is_some_and(|rest| rest == "s" || rest == "es")
}

/// The words of the list in a text, with their lines. A plural counts too. A word of the text
/// that holds none by its parts counts as a whole, in any case: `GoBLin` is `goblin`, and so do
/// such words in a row: `FiRsT-PeRsOn` is `first-person`.
pub fn words_in(text: &str, words: &[Vec<String>]) -> Vec<(usize, String)> {
    let parts = parts(text);
    let mut found = vec![];
    let mut held = BTreeSet::new();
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
                .all(|(i, (got, want))| same(&got.text, want, i == last));
            if matches {
                held.extend(window.iter().map(|p| p.word));
                found.push((at, window[0].line, word.join("-")));
            }
        }
    }
    // The words of the text, each as its first part and the whole in lower case.
    let mut whole_words: Vec<(usize, &Part, String)> = vec![];
    let mut at = 0;
    while let Some(first) = parts.get(at) {
        let end = at
            + parts[at..]
                .iter()
                .take_while(|p| p.word == first.word)
                .count();
        let whole = parts[at..end].iter().map(|p| p.text.as_str()).collect();
        whole_words.push((at, first, whole));
        at = end;
    }
    // A run of words, such as `FiRsT-PeRsOn`, counts when each is whole parts of the word of the
    // list. The longest run counts, and a word counts once.
    let mut w = 0;
    'words: while w < whole_words.len() {
        for word in words {
            for n in (1..=word.len()).rev() {
                let Some(run) = whole_words.get(w..w + n) else {
                    continue;
                };
                if run.iter().any(|r| held.contains(&r.1.word)) {
                    continue;
                }
                let mut ends = vec![];
                let mut len = 0;
                for part in word {
                    len += part.len();
                    ends.push(len);
                }
                let mut len = 0;
                let aligned = run[..n - 1].iter().all(|r| {
                    len += r.2.len();
                    ends.contains(&len)
                });
                let text: String = run.iter().map(|r| r.2.as_str()).collect();
                if aligned && same(&text, &word.concat(), true) {
                    found.push((run[0].0, run[0].1.line, word.join("-")));
                    w += n;
                    continue 'words;
                }
            }
        }
        w += 1;
    }
    found.sort_by_key(|(at, _, _)| *at);
    found
        .into_iter()
        .map(|(_, line, word)| (line, word))
        .collect()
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

    /// The dependencies of a manifest on a game or a block, each at the line that declares it.
    pub fn leaks(&self, file: &Path, text: &str) -> Result<Vec<Leak>> {
        let manifest = DeTable::parse(text).map_err(|e| format!("{}: {e}", file.display()))?;
        let manifest = manifest.get_ref();
        let folder = file.parent().unwrap_or(Path::new(""));
        let mut tables = vec![manifest];
        let targets = manifest.get("target").and_then(|t| t.get_ref().as_table());
        tables.extend(
            targets
                .into_iter()
                .flat_map(|t| t.values())
                .filter_map(|t| t.get_ref().as_table()),
        );
        let mut found = vec![];
        for table in tables {
            for kind in [
                "dependencies",
                "dev-dependencies",
                "dev_dependencies",
                "build-dependencies",
                "build_dependencies",
            ] {
                let deps = table.get(kind).and_then(|d| d.get_ref().as_table());
                for (key, dep) in deps.into_iter().flatten() {
                    let (key_span, key) = (key.span(), key.get_ref().as_ref());
                    let dep = dep.get_ref();
                    let field = |name: &str| dep.as_table().and_then(|t| t.get(name));
                    let text_of = |name: &str| field(name).and_then(|v| v.get_ref().as_str());
                    let name = text_of("package").unwrap_or(key);
                    let path = match text_of("path") {
                        Some(path) => Some(normal(&folder.join(path))),
                        None if field("workspace").and_then(|v| v.get_ref().as_bool())
                            == Some(true) =>
                        {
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
                            line: line_at(text, key_span.start),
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

/// The line of a byte of a text.
fn line_at(text: &str, at: usize) -> usize {
    text.get(..at).unwrap_or(text).matches('\n').count() + 1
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

/// `../../games/arena`, `../blocks` and `/../games`, as `concat!` joins it to
/// `CARGO_MANIFEST_DIR`, do: they go up out of the crate. So does `games/arena`, from the root of
/// the repository, also with a name filled in, as `games/${name}` or `games/{name}`. `blocks/fire`
/// doesn't: it's a folder of a project.
fn goes_to_games(path: &str) -> bool {
    let path = path
        .strip_prefix('/')
        .filter(|p| p.starts_with(".."))
        .unwrap_or(path);
    let mut rest = path.trim_start_matches("./");
    let mut up = false;
    while let Some(next) = rest.strip_prefix("../") {
        rest = next.trim_start_matches("./");
        up = true;
    }
    let into = |game: &str| rest.strip_prefix(game).and_then(|r| r.strip_prefix('/'));
    let named = into("games").is_some_and(is_named);
    named
        || up
            && GAMES.iter().any(|game| {
                rest.strip_prefix(game)
                    .is_some_and(|after| after.is_empty() || after.starts_with('/'))
            })
}

/// Whether a path starts with the name of a folder: letters, digits, `_-.`, and names filled in,
/// as `${names[i]}` or `{name}`. What a `{…}` holds is code, so any text goes there, also `/`.
fn is_named(path: &str) -> bool {
    let mut depth = 0usize;
    let mut any = false;
    for c in path.chars() {
        match c {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth > 0 => {}
            '/' => break,
            c if c.is_alphanumeric() || "_-.$".contains(c) => {}
            _ => return false,
        }
        any = true;
    }
    any && depth == 0
}

/// The sources besides Rust that can read a file, by their extension.
const SCRIPTS: [&str; 10] = [
    "js", "mjs", "cjs", "ts", "jsx", "tsx", "py", "sh", "bash", "html",
];

/// Where the scanner of `script_reads` is, inside a string in quotes. A string keeps where its
/// text starts in the scanned text, so that a string inside `${…}` is checked on its own too.
enum In {
    /// A string in `'` or `"`.
    Text(char, usize),
    /// A template in backticks.
    Template(usize),
    /// Code filled into a template, as `${…}`, with the number of `{` still open in it.
    Code(usize),
}

/// The places where a script, such as JavaScript or Python, reads the files of games: a string in
/// quotes, on one line, as in `goes_to_games`. A template's `${…}` may hold strings and templates
/// of its own: they belong to the outer string, which ends only at its own quote, and each is also
/// checked when its own quote closes.
pub fn script_reads(text: &str) -> Vec<Leak> {
    let mut found = vec![];
    for (at, line) in text.lines().enumerate() {
        let mut stack: Vec<In> = vec![];
        let mut inside = String::new();
        let mut escaped = false;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            let Some(top) = stack.last_mut() else {
                match c {
                    '"' | '\'' => stack.push(In::Text(c, 0)),
                    '`' => stack.push(In::Template(0)),
                    _ => {}
                }
                continue;
            };
            if escaped {
                inside.push(c);
                escaped = false;
                continue;
            }
            match top {
                In::Text(..) | In::Template(_) if c == '\\' => {
                    escaped = true;
                    continue;
                }
                In::Text(q, start) if c == *q => {
                    let start = *start;
                    stack.pop();
                    if !stack.is_empty() {
                        check(&inside[start..], at, &mut found);
                    }
                }
                In::Template(start) if c == '`' => {
                    let start = *start;
                    stack.pop();
                    if !stack.is_empty() {
                        check(&inside[start..], at, &mut found);
                    }
                }
                In::Template(_) if c == '$' && chars.peek() == Some(&'{') => {
                    inside.push(c);
                    inside.push('{');
                    chars.next();
                    stack.push(In::Code(0));
                    continue;
                }
                In::Text(..) | In::Template(_) => {}
                In::Code(open) => match c {
                    '{' => *open += 1,
                    '}' if *open > 0 => *open -= 1,
                    '}' => {
                        stack.pop();
                    }
                    // The text of the string starts after its quote, which is pushed below.
                    '"' | '\'' => stack.push(In::Text(c, inside.len() + c.len_utf8())),
                    '`' => stack.push(In::Template(inside.len() + 1)),
                    _ => {}
                },
            }
            if stack.is_empty() {
                check(&inside, at, &mut found);
                inside.clear();
            } else {
                inside.push(c);
            }
        }
    }
    found
}

/// Adds a leak if the string `inside`, on the line `at` counted from 0, reads the files of a game.
fn check(inside: &str, at: usize, found: &mut Vec<Leak>) {
    if goes_to_games(inside) {
        found.push(Leak {
            line: at + 1,
            code: "game-file".into(),
            text: format!("`{inside}` reads the files of a game or block: {WHY}"),
        });
    }
}

/// The leaks of a text file in `crates/` or `apps/`: the words, and in Rust or a script the files
/// it reads.
pub fn in_file(file: &Path, text: &str, words: &[Vec<String>]) -> Result<Vec<Leak>> {
    let mut found: Vec<Leak> = words_in(text, words)
        .into_iter()
        .map(|(line, word)| Leak {
            line,
            code: format!("genre {word}"),
            text: format!("`{word}` names one game or genre: {WHY}"),
        })
        .collect();
    let extension = file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    if extension == "rs" {
        found.extend(reads(text).map_err(|e| format!("{}: {e}", file.display()))?);
    } else if SCRIPTS.contains(&extension) {
        found.extend(script_reads(text));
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

/// The files that the list `now` allows more leaks than `before`: a loosening of the gate.
pub fn more(before: &BTreeMap<PathBuf, usize>, now: &BTreeMap<PathBuf, usize>) -> Vec<String> {
    now.iter()
        .filter_map(|(file, &n)| {
            let old = before.get(file).copied().unwrap_or_default();
            (n > old).then(|| format!("{}: {old} to {n}", file.display()))
        })
        .collect()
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
            "SuperHEROic",
        ] {
            assert_eq!(words_in(text, &words()), [], "{text}");
        }
    }

    #[test]
    fn finds_words_in_mixed_case() {
        let text = "GoBLin aReNa\nHEROes FirstPERSON\nhero_GoBLin\nFiRsT-PeRsOn fIrSt_PeRsOnS\n\
                    FiRsT pErSoN";
        assert_eq!(
            words_in(text, &words()),
            [
                (1, "goblin".to_owned()),
                (1, "arena".into()),
                (2, "hero".into()),
                (2, "first-person".into()),
                (3, "hero".into()),
                (3, "goblin".into()),
                (4, "first-person".into()),
                (4, "first-person".into()),
                (5, "first-person".into()),
            ]
        );
        // The words of a run must be whole parts of the word: once each, and not split elsewhere.
        for text in ["FiRs TpErSoN", "fIrSt", "PeRsOn", "FiRsT, the pErSoN"] {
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
            "/../../games/demo/data.json",
            "/../blocks",
            "games/demo/data.json",
            "./games/arena",
            "games/${name}/data.json",
            "games/{name}/data.json",
            "games/${names[i]}/data.json",
            "games/${a ? 'x/y' : `z`}/data.json",
            "games/{names[i]}",
        ] {
            assert!(goes_to_games(path), "{path}");
        }
        for path in [
            "blocks/fire/KB.md",
            "games",
            "blocks",
            "../crates/blocks",
            "../gamesx",
            "/games/arena",
            "games/",
            "my/games/arena",
            "games/${name",
            "games/a b/c",
        ] {
            assert!(!goes_to_games(path), "{path}");
        }
        let text = "const A: &str = include_str!(\"../../games/arena/a.json\");\nfn f() {\n    \
                    Path::new(env!(\"CARGO_MANIFEST_DIR\")).join(r#\"../../blocks/lava\"#);\n}\n";
        let lines: Vec<_> = reads(text).unwrap().iter().map(|l| l.line).collect();
        assert_eq!(lines, [1, 3]);
        let text = "const A: &str = concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/../../games/demo/data.json\");\n";
        assert_eq!(reads(text).unwrap().len(), 1);
        let text =
            "fn f(name: &str) -> String {\n    read(format!(\"games/{name}/data.json\"))\n}\n";
        let lines: Vec<_> = reads(text).unwrap().iter().map(|l| l.line).collect();
        assert_eq!(lines, [2]);
    }

    #[test]
    fn finds_reads_in_scripts() {
        let text = "// Don't read 'blocks/fire/KB.md' here.\nconst a = join(root, \"games/demo/data.json\");\n\
                    open('../../blocks/lava/a.toml')\nx = `../games/${name}`; y = \"a\\\"b\"\n";
        let lines: Vec<_> = script_reads(text).iter().map(|l| l.line).collect();
        assert_eq!(lines, [2, 3, 4]);
        let read = "const a = readFileSync(join(root, `games/${name}/data.json`));\n";
        assert_eq!(script_reads(read).len(), 1);
        let read = "const a = readFileSync(join(root, `games/${names[i]}/data.json`));\n";
        assert_eq!(script_reads(read).len(), 1);
        // Quotes and backticks inside `${…}` don't end the template.
        let read = "const a = readFileSync(`games/${a ? 'x/y' : `z`}/data.json`);\n";
        let found = script_reads(read);
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .text
                .starts_with("`games/${a ? 'x/y' : `z`}/data.json`"),
            "{}",
            found[0].text
        );
        let read = "const a = `games/${f(\"x\")}/a.json`, b = '../games/x';\n";
        assert_eq!(script_reads(read).len(), 2);
        // A string inside `${…}` is checked on its own, also when the outer one reads nothing.
        let read = "const output = `data: ${readFileSync('games/demo/data.json')}`;\n";
        let found = script_reads(read);
        assert_eq!(found.len(), 1);
        assert!(
            found[0].text.starts_with("`games/demo/data.json`"),
            "{}",
            found[0].text
        );
        let read = "const o = `a ${`b ${read(\"../games/x\")}`}`;\n";
        assert_eq!(script_reads(read).len(), 1);
        let file = Path::new("apps/player/web/run.mjs");
        let found = in_file(file, text, &words()).unwrap();
        assert_eq!(found.len(), 3);
        assert!(found.iter().all(|l| l.code == "game-file"));
        // Not a script: the words only.
        assert_eq!(in_file(Path::new("a.txt"), text, &words()).unwrap(), []);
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
        // Each at the line that declares it: a table of its own, and the same key twice.
        let manifest = "[package]\nname = \"fake\"\n\n[target.'cfg(unix)'.dependencies]\n\
                        kepler-arena = { workspace = true }\n\n[target.'cfg(windows)'.dependencies]\n\
                        kepler-arena = { workspace = true }\n\n[dev-dependencies.lava]\npath = \
                        \"../../../blocks/lava\"\n";
        let found = packages().leaks(file, manifest).unwrap();
        let lines: Vec<_> = found.iter().map(|l| l.line).collect();
        assert_eq!(lines, [5, 8, 10]);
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
