//! Rules that a compiler can't check.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use crate::{
    Result,
    run::{output, read},
    tools::hex_sha256,
};

/// Never in the default build of a `sim` crate. A name also stands for `name-...` and `name_...`.
const BANNED: [&str; 10] = [
    "wgpu",
    "egui",
    "eframe",
    "winit",
    "wasmtime",
    "cranelift",
    "rand",
    "getrandom",
    "rayon",
    "tokio",
];

pub fn check() -> Result {
    let mut problems = vec![];
    manifests(&mut problems)?;
    dependencies(&mut problems)?;
    sources(&mut problems)?;
    corpora(&mut problems)?;
    if problems.is_empty() {
        println!("rules pass");
        return Ok(());
    }
    Err(problems.join("\n"))
}

/// Files under version control and new ones, without ignored ones.
fn files(folders: &[&str]) -> Result<Vec<PathBuf>> {
    let mut args = vec![
        "ls-files",
        "-z",
        "--cached",
        "--others",
        "--exclude-standard",
        "--",
    ];
    args.extend(folders);
    let list = output("git", &args)?;
    let unique: BTreeSet<&str> = list.split('\0').filter(|f| !f.is_empty()).collect();
    // A deleted file stays listed until the commit.
    Ok(unique
        .into_iter()
        .map(PathBuf::from)
        .filter(|f| f.exists())
        .collect())
}

/// Nobody turns off the lints: the root's are the ones in `gates`, and each crate uses them.
fn manifests(problems: &mut Vec<String>) -> Result {
    let want = read("gates/rules/lints.toml")?;
    let table: Vec<&str> = want.lines().filter(|l| !l.starts_with('#')).collect();
    let root = read("Cargo.toml")?;
    if !root.contains(table.join("\n").trim()) || root.matches("[workspace.lints").count() != 2 {
        problems.push("Cargo.toml: the lints differ from gates/rules/lints.toml".into());
    }
    for file in files(&["*Cargo.toml"])? {
        let text = read(&file)?;
        if text.contains("[package]") && !text.contains("[lints]\nworkspace = true") {
            problems.push(format!(
                "{}: add `[lints] workspace = true`",
                file.display()
            ));
        }
    }
    for file in files(&["*clippy.toml"])? {
        if file != Path::new("crates/sim/clippy.toml") {
            problems.push(format!("{}: it would replace the lints", file.display()));
        }
    }
    Ok(())
}

fn dependencies(problems: &mut Vec<String>) -> Result {
    for manifest in files(&["crates/sim/*/Cargo.toml"])? {
        let path = manifest.display().to_string();
        let tree = output(
            "cargo",
            &[
                "tree",
                "--locked",
                "--manifest-path",
                &path,
                "--edges",
                "normal",
                "--target",
                "all",
                "--prefix",
                "none",
                "--format",
                "{p}",
            ],
        )?;
        let names: BTreeSet<&str> = tree.lines().filter_map(|l| l.split(' ').next()).collect();
        for name in names {
            if let Some(ban) = banned(name) {
                problems.push(format!(
                    "{path}: a sim crate can't depend on {ban} (`{name}`)"
                ));
            }
        }
    }
    Ok(())
}

fn banned(name: &str) -> Option<&'static str> {
    BANNED.into_iter().find(|ban| {
        name.strip_prefix(ban)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(['-', '_']))
    })
}

fn sources(problems: &mut Vec<String>) -> Result {
    let list = read("gates/rules/exceptions.txt")?;
    let mut exceptions = BTreeMap::new();
    for line in list
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let (what, why) = line
            .split_once(" # ")
            .ok_or_else(|| format!("gates/rules/exceptions.txt: no reason: {line}"))?;
        exceptions.insert(what.trim().to_owned(), why);
    }
    for file in files(&["crates/sim/*.rs", "gates/scenes/*.rs"])? {
        for (line, problem) in in_source(&read(&file)?) {
            let key = format!("{} {}", file.display(), problem.code());
            if exceptions.remove(&key).is_none() {
                problems.push(format!("{}:{line}: {}", file.display(), problem.text()));
            }
        }
    }
    for (key, _) in exceptions {
        problems.push(format!("gates/rules/exceptions.txt: not needed: {key}"));
    }
    Ok(())
}

/// What serde can't tell our encoder: it drops a field, or saves what only a self-describing
/// format can load.
const SERDE: [&str; 6] = [
    "skip",
    "skip_serializing",
    "skip_deserializing",
    "skip_serializing_if",
    "tag",
    "untagged",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Problem {
    Allow,
    Static,
    Skip,
}

impl Problem {
    fn code(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Static => "static",
            Self::Skip => "skip",
        }
    }

    fn text(self) -> &'static str {
        match self {
            Self::Allow => "this turns off a determinism lint",
            Self::Static => "a snapshot misses state in a `static`: keep it in the world",
            Self::Skip => "a snapshot can't hold a type with this serde attribute",
        }
    }
}

/// The problems in a source file, with their lines. It reads words, not Rust, so it's strict: it
/// also sees code in macros.
fn in_source(text: &str) -> Vec<(usize, Problem)> {
    let code = code_only(text);
    let mut found = vec![];
    let line = |at: usize| code[..at].matches('\n').count() + 1;

    for (at, _) in code.match_indices("#") {
        let Some(attribute) = attribute(&code[at..]) else {
            continue;
        };
        let words: Vec<&str> = words(attribute).collect();
        let has = |word: &str| words.contains(&word);
        let off = has("allow") || has("expect") || has("warn");
        let lint = words.iter().any(|w| w.starts_with("disallowed_"));
        if off && (lint || has("all") || has("style") || has("warnings")) {
            found.push((line(at), Problem::Allow));
        }
        if has("serde") && SERDE.into_iter().any(has) {
            found.push((line(at), Problem::Skip));
        }
    }
    let cells = [
        "Cell",
        "RefCell",
        "UnsafeCell",
        "OnceCell",
        "LazyCell",
        "Mutex",
        "RwLock",
        "OnceLock",
        "LazyLock",
        "mut",
    ];
    for (at, _) in code.match_indices("static ") {
        // `&'static str` isn't an item.
        if code[..at].ends_with(|c: char| c == '\'' || c == '_' || c.is_alphanumeric()) {
            continue;
        }
        let item = code[at..].split(['=', ';']).next().unwrap_or_default();
        if words(item).any(|w| cells.contains(&w) || w.starts_with("Atomic")) {
            found.push((line(at), Problem::Static));
        }
    }
    found.sort_by_key(|f| f.0);
    found
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c != '_' && !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
}

/// `#[...]` or `#![...]` at the start of `text`.
fn attribute(text: &str) -> Option<&str> {
    let rest = text[1..].trim_start();
    let rest = rest.strip_prefix('!').unwrap_or(rest).trim_start();
    let rest = rest.strip_prefix('[')?;
    let mut depth = 1;
    for (i, c) in rest.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(&rest[..i]);
        }
    }
    None
}

/// Drops comments and what is inside string literals, and keeps the line breaks.
fn code_only(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let breaks = |part: &str| "\n".repeat(part.matches('\n').count());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let raw = rest.strip_prefix('r').map(|r| r.trim_start_matches('#'));
        let in_word = out.ends_with(|c: char| c == '_' || c.is_alphanumeric());
        let length = if rest.starts_with("//") {
            rest.find('\n').unwrap_or(rest.len())
        } else if rest.starts_with("/*") {
            block_comment(rest)
        } else if raw.is_some_and(|r| r.starts_with('"')) && (!in_word || out.ends_with('b')) {
            let hashes = rest[1..].len() - raw.map_or(0, str::len);
            let end = format!("\"{}", "#".repeat(hashes));
            let start = hashes + 2;
            rest[start..]
                .find(&end)
                .map_or(rest.len(), |at| start + at + end.len())
        } else if c == '"' {
            let mut escaped = false;
            let end = rest[1..].find(|c| {
                let ends = c == '"' && !escaped;
                escaped = c == '\\' && !escaped;
                ends
            });
            end.map_or(rest.len(), |at| at + 2)
        } else if rest.starts_with("'\"'") {
            3
        } else if rest.starts_with("'\\\"'") {
            4
        } else {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        };
        out.push_str(&breaks(&rest[..length]));
        out.push(' ');
        rest = &rest[length..];
    }
    out
}

/// The length of the comment at the start. They nest.
fn block_comment(text: &str) -> usize {
    let mut depth = 0;
    let mut at = 0;
    while at < text.len() {
        if text[at..].starts_with("/*") {
            depth += 1;
            at += 2;
        } else if text[at..].starts_with("*/") {
            depth -= 1;
            at += 2;
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
        if depth == 0 {
            break;
        }
    }
    at
}

/// The vendored UGAS files are the ones we copied, no more and no less.
fn corpora(problems: &mut Vec<String>) -> Result {
    let root = Path::new("gates/ugas");
    let mut expected = BTreeMap::new();
    for line in read(root.join("SHA256SUMS"))?.lines() {
        let (hash, name) = line.split_once("  ").ok_or("SHA256SUMS: a bad line")?;
        expected.insert(root.join(name), hash.to_owned());
    }
    let own = [root.join("SHA256SUMS"), root.join("README.md")];
    for file in files(&["gates/ugas"])? {
        if own.contains(&file) {
            continue;
        }
        let bytes = std::fs::read(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        match expected.remove(&file) {
            Some(hash) if hash == hex_sha256(&bytes) => {}
            Some(_) => problems.push(format!("{}: changed", file.display())),
            None => problems.push(format!("{}: not in SHA256SUMS", file.display())),
        }
    }
    problems.extend(expected.keys().map(|f| format!("{}: missing", f.display())));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn codes(text: &str) -> Vec<(usize, &'static str)> {
        in_source(text)
            .iter()
            .map(|(line, p)| (*line, p.code()))
            .collect()
    }

    #[test]
    fn finds_ways_around_the_rules() {
        for (text, expected) in [
            ("#[allow(clippy::disallowed_types)]", "allow"),
            (
                "#![allow(\n    dead_code,\n    clippy::disallowed_methods\n)]",
                "allow",
            ),
            ("#[cfg_attr(test, expect(clippy::all))]", "allow"),
            ("# [ allow ( clippy :: style ) ]", "allow"),
            (
                "static CACHE: Mutex<Vec<u8>> = Mutex::new(vec![]);",
                "static",
            ),
            ("pub static mut X: u8 = 0;", "static"),
            (
                "static N: std::sync::atomic::AtomicU64 = todo!();",
                "static",
            ),
            ("struct A { #[serde(default, skip)] x: u8 }", "skip"),
            ("#[cfg_attr(all(), serde(skip_serializing))]", "skip"),
            ("#[serde(\n    default = \"a::b\",\n    skip,\n)]", "skip"),
            ("#[serde(skip_deserializing)]", "skip"),
            (
                "struct C(#[serde(skip_serializing_if = \"f\")] X, u8);",
                "skip",
            ),
            ("#[serde(tag = \"kind\")]", "skip"),
            ("#[serde(untagged)]", "skip"),
            ("#[serde (rename(serialize = \")]\"), skip)]", "skip"),
        ] {
            assert_eq!(codes(text), [(1, expected)], "{text}");
        }
        for before in [
            "\n/* a /* b */\n */",
            "\"\\\"//\"\n\n",
            "r#\"\"/*\n\"#\n",
            "'\"'\n\n",
            "b\"\n\\\\\"\n",
        ] {
            let text = format!("{before} static mut X: u8 = 0;");
            assert_eq!(codes(&text), [(3, "static")], "{text}");
        }
    }

    #[test]
    fn leaves_the_rest_alone() {
        for text in [
            "#[allow(clippy::cast_precision_loss)] // Small integers.",
            "#[cfg(all(test, unix))]",
            "const NAME: &'static str = \"x\";",
            "static NAMES: [&str; 2] = [\"Mutex\", \"x\"];",
            "// #[allow(clippy::disallowed_types)]",
            "/* static mut X */",
            "let x = items.iter().skip(1);",
            "#[serde(rename = \"skip\")]",
            "#[serde(rename_all = \"tag\")]",
            "#[serde(default)] skip: u8",
            "let x = r##\"#[serde(skip)] \"# static mut\"##;",
        ] {
            assert_eq!(codes(text), [], "{text}");
        }
    }

    #[test]
    fn bans_a_family_of_crates() {
        assert_eq!(banned("wgpu-core"), Some("wgpu"));
        assert_eq!(banned("wasmtime"), Some("wasmtime"));
        assert_eq!(banned("operand"), None);
        assert_eq!(banned("randomize"), None);
    }
}
