//! The guide in `docs/guide/`, and the bundle of docs that a release attaches: see
//! `docs/decisions/0007-docs-bundles.md`.
//!
//! A bundle `kepler-docs-<version>.tar.gz` holds `manifest.json`, the guide in `guide/` and the
//! rustdoc HTML of the public crates in `api/`. The same commit gives the same bytes: entries are
//! sorted, and their time is that of the commit.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Component, Path, PathBuf},
};

use serde_json::{Value, json};

use crate::{
    Result,
    run::{command, output, read, show_command, target},
    tools::hex_sha256,
};

/// Where the guide lives, from the root of the checkout.
const GUIDE: &str = "docs/guide";

/// The format of `manifest.json` and `versions.json`. A site that reads them checks it.
const FORMAT: u32 = 1;

/// The kinds of `:::kind` callouts that a site must know how to show.
const CALLOUTS: [&str; 2] = ["note", "warning"];

/// Checks the guide, for `cargo xtask rules`.
pub fn check(problems: &mut Vec<String>) -> Result {
    problems.extend(guide_problems(&read_guide(Path::new(GUIDE))?));
    Ok(())
}

/// `cargo xtask docs --check`: only the guide, without a build.
pub fn check_only() -> Result {
    let problems = guide_problems(&read_guide(Path::new(GUIDE))?);
    if problems.is_empty() {
        println!("the guide passes");
        return Ok(());
    }
    Err(problems.join("\n"))
}

/// The files of the guide, by their path inside it, with `/` between folders.
fn read_guide(root: &Path) -> Result<BTreeMap<String, Vec<u8>>> {
    let mut files = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder)
            .map_err(|e| format!("can't list {}: {e}", folder.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            let bytes =
                std::fs::read(&path).map_err(|e| format!("can't read {}: {e}", path.display()))?;
            files.insert(inner_path(root, &path)?, bytes);
        }
    }
    Ok(files)
}

fn inner_path(root: &Path, path: &Path) -> Result<String> {
    let inner = path
        .strip_prefix(root)
        .map_err(|_| format!("{} isn't in {}", path.display(), root.display()))?;
    let parts: Option<Vec<&str>> = inner.components().map(|c| c.as_os_str().to_str()).collect();
    parts
        .map(|parts| parts.join("/"))
        .ok_or_else(|| format!("{} isn't UTF-8", path.display()))
}

/// What the front matter of a page says.
#[derive(Debug, PartialEq)]
struct Front {
    title: String,
    order: u32,
    section: String,
}

/// A page, as the check reads it.
struct Page<'a> {
    front: Front,
    body: &'a str,
    /// The line of the body's first line in the file, counted from 1.
    first_line: usize,
}

/// Each problem of the guide, one line each, naming the file.
fn guide_problems(files: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
    let mut problems = vec![];
    let sections = match files.get("nav.json") {
        None => {
            problems.push(format!("{GUIDE}/nav.json is missing"));
            vec![]
        }
        Some(bytes) => nav_sections(bytes).unwrap_or_else(|e| {
            problems.push(format!("{GUIDE}/nav.json: {e}"));
            vec![]
        }),
    };
    let known: BTreeSet<&str> = sections.iter().map(String::as_str).collect();

    let mut pages = BTreeMap::new();
    for (path, bytes) in files.iter().filter(|(path, _)| path.ends_with(".md")) {
        let Ok(text) = std::str::from_utf8(bytes) else {
            problems.push(format!("{GUIDE}/{path}: isn't UTF-8"));
            continue;
        };
        match page(text) {
            Ok(page) => {
                pages.insert(path.as_str(), page);
            }
            Err(e) => problems.push(format!("{GUIDE}/{path}: {e}")),
        }
    }

    // Two pages with the same order would come in either order.
    let mut orders: BTreeMap<(&str, u32), &str> = BTreeMap::new();
    for (path, page) in &pages {
        let section = page.front.section.as_str();
        if !known.is_empty() && !known.contains(section) {
            problems.push(format!(
                "{GUIDE}/{path}: section `{section}` isn't in nav.json"
            ));
        }
        if let Some(other) = orders.insert((section, page.front.order), path) {
            problems.push(format!(
                "{GUIDE}/{path}: order {} in section `{section}` is also that of {other}",
                page.front.order
            ));
        }
    }
    for section in &sections {
        if !pages.values().any(|page| &page.front.section == section) {
            problems.push(format!("{GUIDE}/nav.json: section `{section}` has no page"));
        }
    }

    let anchors: BTreeMap<&str, BTreeSet<String>> = pages
        .iter()
        .map(|(path, page)| (*path, anchors(page.body)))
        .collect();
    for (path, page) in &pages {
        for problem in callouts(page.body) {
            problems.push(format!("{GUIDE}/{path}:{}", located(page, problem)));
        }
        for (line, link) in links(page.body) {
            if let Err(e) = resolve(path, &link, files, &anchors) {
                problems.push(format!(
                    "{GUIDE}/{path}:{}: link `{link}` {e}",
                    page.first_line + line
                ));
            }
        }
    }
    problems
}

fn located(page: &Page, (line, problem): (usize, String)) -> String {
    format!("{}: {problem}", page.first_line + line)
}

/// The ids of the sections in `nav.json`, in their order.
///
/// ```json
/// { "sections": [{ "id": "start", "title": "Getting started" }] }
/// ```
fn nav_sections(bytes: &[u8]) -> Result<Vec<String>> {
    let nav: Value = serde_json::from_slice(bytes).map_err(|e| format!("isn't JSON: {e}"))?;
    let Some(list) = nav.get("sections").and_then(Value::as_array) else {
        return Err("has no list `sections`".into());
    };
    let mut ids = vec![];
    for (i, section) in list.iter().enumerate() {
        let text = |key: &str| {
            section
                .get(key)
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
        };
        let (Some(id), Some(_)) = (text("id"), text("title")) else {
            return Err(format!("section {} needs an `id` and a `title`", i + 1));
        };
        if !id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(format!("section id `{id}` has more than a-z, 0-9 and -"));
        }
        if ids.iter().any(|known| known == id) {
            return Err(format!("section id `{id}` comes twice"));
        }
        ids.push(id.to_owned());
    }
    Ok(ids)
}

/// Splits a page into its front matter and its body.
fn page(text: &str) -> Result<Page<'_>> {
    let Some(rest) = text.strip_prefix("---\n") else {
        return Err("doesn't start with front matter: a line `---`".into());
    };
    let Some(end) = rest
        .find("\n---\n")
        .map(|i| i + 1)
        .or_else(|| rest.strip_prefix("---\n").map(|_| 0))
    else {
        return Err("front matter has no closing `---`".into());
    };
    let (head, body) = (&rest[..end], &rest[end + "---\n".len()..]);
    let front = front(head)?;
    Ok(Page {
        front,
        body,
        first_line: head.lines().count() + 3,
    })
}

/// Reads `key: value` lines: `title`, `order` and `section`, each once.
fn front(head: &str) -> Result<Front> {
    let mut values: BTreeMap<&str, &str> = BTreeMap::new();
    for line in head.lines() {
        let Some((key, value)) = line.split_once(':') else {
            return Err(format!("front matter line `{line}` isn't `key: value`"));
        };
        let key = key.trim();
        if !["title", "order", "section"].contains(&key) {
            return Err(format!(
                "front matter has `{key}`: only title, order and section"
            ));
        }
        if values.insert(key, value.trim()).is_some() {
            return Err(format!("front matter has `{key}` twice"));
        }
    }
    let get = |key: &str| {
        values
            .get(key)
            .copied()
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("front matter needs `{key}`"))
    };
    let title = unquote(get("title")?);
    if title.is_empty() {
        return Err("front matter needs `title`".into());
    }
    let order = get("order")?;
    let order = order
        .parse()
        .map_err(|_| format!("front matter `order: {order}` isn't a whole number"))?;
    let section = unquote(get("section")?).to_owned();
    Ok(Front {
        title: title.to_owned(),
        order,
        section,
    })
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|v| v.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

/// The lines of a body outside fenced code, with their index from 0.
fn prose(body: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut fence: Option<String> = None;
    body.lines().enumerate().filter(move |(_, line)| {
        let trimmed = line.trim_start();
        let indent = line.len() - trimmed.len();
        let marker: String = trimmed
            .chars()
            .take_while(|c| *c == '`' || *c == '~')
            .collect();
        let opens = indent < 4
            && marker.len() >= 3
            && marker.chars().all(|c| c == marker.as_bytes()[0] as char);
        match &fence {
            Some(open) => {
                // A fence closes with at least as many of the same, and nothing after them.
                if opens
                    && marker.starts_with(open.as_str())
                    && trimmed[marker.len()..].trim().is_empty()
                {
                    fence = None;
                }
                false
            }
            None if opens => {
                fence = Some(marker);
                false
            }
            None => true,
        }
    })
}

/// A line without its inline code, so that `[a](b)` in backticks is no link.
fn without_code(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(start) = rest.find('`') {
        out.push_str(&rest[..start]);
        let run = rest[start..].bytes().take_while(|b| *b == b'`').count();
        let after = &rest[start + run..];
        let close = "`".repeat(run);
        match after.find(&close) {
            Some(end) => rest = &after[end + run..],
            None => {
                out.push_str(&rest[start..start + run]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// The targets of the links and pictures of a body, with the index of their line.
fn links(body: &str) -> Vec<(usize, String)> {
    let mut found = vec![];
    for (index, line) in prose(body) {
        let line = without_code(line);
        // A reference definition: `[name]: target`.
        let trimmed = line.trim_start();
        if line.len() - trimmed.len() < 4
            && trimmed.starts_with('[')
            && let Some(end) = trimmed.find("]:")
        {
            if let Some(target) = trimmed[end + 2..].split_whitespace().next() {
                found.push((index, unangle(target).to_owned()));
            }
            continue;
        }
        let mut rest = line.as_str();
        while let Some(start) = rest.find("](") {
            let after = &rest[start + 2..];
            let target = if let Some(inner) = after.strip_prefix('<') {
                inner.split('>').next().unwrap_or("")
            } else {
                // Up to the closing parenthesis, which may follow nested ones, or a title.
                let mut depth = 0;
                let end = after
                    .char_indices()
                    .find(|&(_, c)| {
                        match c {
                            '(' => depth += 1,
                            ')' if depth == 0 => return true,
                            ')' => depth -= 1,
                            _ => {}
                        }
                        c.is_whitespace()
                    })
                    .map_or(after.len(), |(i, _)| i);
                &after[..end]
            };
            found.push((index, target.to_owned()));
            rest = after;
        }
        for attribute in ["href=\"", "src=\""] {
            let mut rest = line.as_str();
            while let Some(start) = rest.find(attribute) {
                let after = &rest[start + attribute.len()..];
                let end = after.find('"').unwrap_or(after.len());
                found.push((index, after[..end].to_owned()));
                rest = &after[end..];
            }
        }
    }
    found
}

fn unangle(target: &str) -> &str {
    target
        .strip_prefix('<')
        .and_then(|t| t.strip_suffix('>'))
        .unwrap_or(target)
}

/// Whether a link reaches a file of the guide, and a heading of it after `#`. A link with a
/// scheme leaves the guide, which the check can't follow.
fn resolve(
    from: &str,
    link: &str,
    files: &BTreeMap<String, Vec<u8>>,
    anchors: &BTreeMap<&str, BTreeSet<String>>,
) -> std::result::Result<(), String> {
    if link.is_empty() {
        return Err("is empty".into());
    }
    let scheme = link.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'-' || b == b'.')
    });
    if scheme {
        return Ok(());
    }
    let (path, anchor) = match link.split_once('#') {
        Some((path, anchor)) => (path, Some(anchor)),
        None => (link, None),
    };
    let path = path.split('?').next().unwrap_or(path);
    let file = if path.is_empty() {
        from.to_owned()
    } else {
        if path.starts_with('/') {
            return Err("starts at the root: use a path from this page".into());
        }
        let folder = Path::new(from).parent().unwrap_or(Path::new(""));
        let joined = folder.join(path);
        let mut parts: Vec<&str> = vec![];
        for component in joined.components() {
            match component {
                Component::Normal(part) => parts.push(part.to_str().unwrap_or("")),
                Component::ParentDir => {
                    parts
                        .pop()
                        .ok_or_else(|| format!("leaves {GUIDE}: link to GitHub instead"))?;
                }
                _ => {}
            }
        }
        let file = parts.join("/");
        if !files.contains_key(&file) {
            return Err(format!("names {GUIDE}/{file}, which isn't there"));
        }
        file
    };
    if let Some(anchor) = anchor {
        let Some(known) = anchors.get(file.as_str()) else {
            return Err("has a `#` on a file that isn't a page".into());
        };
        if !known.contains(anchor) {
            return Err(format!("names no heading of {file}"));
        }
    }
    Ok(())
}

/// The anchors of the headings of a body, as GitHub makes them.
fn anchors(body: &str) -> BTreeSet<String> {
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut all = BTreeSet::new();
    for (_, line) in prose(body) {
        let trimmed = line.trim_start();
        let hashes = trimmed.bytes().take_while(|b| *b == b'#').count();
        if line.len() - trimmed.len() >= 4 || !(1..=6).contains(&hashes) {
            continue;
        }
        let text = &trimmed[hashes..];
        if !text.is_empty() && !text.starts_with(' ') {
            continue;
        }
        let base = slug(text.trim().trim_end_matches('#').trim());
        let count = seen.entry(base.clone()).or_insert(0);
        let anchor = if *count == 0 {
            base
        } else {
            format!("{base}-{count}")
        };
        *count += 1;
        all.insert(anchor);
    }
    all
}

/// GitHub's anchor of a heading: lower case, spaces as `-`, without other punctuation.
fn slug(heading: &str) -> String {
    let mut text = String::new();
    // A link in a heading shows only its text.
    let mut rest = heading;
    while let Some(start) = rest.find("](") {
        text.push_str(&rest[..start]);
        rest = rest[start..].split_once(')').map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    text.chars()
        .flat_map(char::to_lowercase)
        .filter_map(|c| match c {
            ' ' => Some('-'),
            c if c.is_alphanumeric() || c == '-' || c == '_' => Some(c),
            _ => None,
        })
        .collect()
}

/// Callouts open with `:::note` or `:::warning`, close with `:::`, and don't nest.
fn callouts(body: &str) -> Vec<(usize, String)> {
    let mut problems = vec![];
    let mut open: Option<usize> = None;
    for (index, line) in prose(body) {
        let Some(rest) = line.trim().strip_prefix(":::") else {
            continue;
        };
        let kind = rest.split_whitespace().next().unwrap_or("");
        match (kind, open) {
            ("", Some(_)) => open = None,
            ("", None) => problems.push((index, "`:::` closes no callout".into())),
            (_, Some(at)) => problems.push((
                index,
                format!("a callout opens inside the one of line {}", at + 1),
            )),
            (kind, None) => {
                if !CALLOUTS.contains(&kind) {
                    problems.push((
                        index,
                        format!("callout `:::{kind}`: only :::note and :::warning"),
                    ));
                }
                open = Some(index);
            }
        }
    }
    if let Some(at) = open {
        problems.push((at, "callout has no closing `:::`".into()));
    }
    problems
}

/// `cargo xtask docs`: checks the guide, builds the rustdoc of the public crates, and packs the
/// bundle into `<target>/docs/`.
pub fn bundle(extend_css: Option<PathBuf>) -> Result {
    check_only()?;
    let version = version()?;
    let commit = output("git", &["rev-parse", "HEAD"])?;
    let date = output("git", &["show", "-s", "--format=%cI", "HEAD"])?;
    let time: u64 = output("git", &["show", "-s", "--format=%ct", "HEAD"])?
        .parse()
        .map_err(|e| format!("the commit's time: {e}"))?;

    let target = target()?;
    let doc = target.join("doc");
    // Crates documented before would be in its index.
    if doc.exists() {
        std::fs::remove_dir_all(&doc)
            .map_err(|e| format!("can't remove {}: {e}", doc.display()))?;
    }
    let mut cargo = command("cargo", &["doc", "--no-deps", "--locked"]);
    for name in public_crates()? {
        cargo.args(["--package", &name]);
    }
    if let Some(css) = &extend_css {
        let css = css
            .canonicalize()
            .map_err(|e| format!("can't find {}: {e}", css.display()))?;
        let flags = rustdoc_flags(
            std::env::var("CARGO_ENCODED_RUSTDOCFLAGS").ok(),
            std::env::var("RUSTDOCFLAGS").ok(),
            &css,
        );
        cargo
            .env_remove("RUSTDOCFLAGS")
            .env("CARGO_ENCODED_RUSTDOCFLAGS", flags);
    }
    show_command(&mut cargo)?;
    if let Some(css) = &extend_css {
        let unknown = unknown_variables(&read(css)?, &rustdoc_css(&doc)?);
        if !unknown.is_empty() {
            return Err(format!(
                "{} sets variables that this rustdoc doesn't use: {}",
                css.display(),
                unknown.join(", ")
            ));
        }
    }

    let mut files = BTreeMap::new();
    for (path, bytes) in read_guide(Path::new(GUIDE))? {
        files.insert(format!("guide/{path}"), bytes);
    }
    for (path, bytes) in read_guide(&doc)? {
        files.insert(format!("api/{path}"), bytes);
    }
    let manifest = manifest(&version, &commit, &date);
    files.insert("manifest.json".into(), manifest.into_bytes());

    let packed = gzip(&tar(&files, time)?);
    let out = target.join("docs");
    std::fs::create_dir_all(&out).map_err(|e| format!("can't make {}: {e}", out.display()))?;
    let path = out.join(format!("kepler-docs-{version}.tar.gz"));
    std::fs::write(&path, &packed).map_err(|e| format!("can't write {}: {e}", path.display()))?;
    println!(
        "{}\n  {} files, {} bytes, sha256 {}",
        path.display(),
        files.len(),
        packed.len(),
        hex_sha256(&packed)
    );
    Ok(())
}

/// The flags for `CARGO_ENCODED_RUSTDOCFLAGS`, with the stylesheet added. `RUSTDOCFLAGS` splits
/// on whitespace, so a path with a space would turn into two arguments. Cargo prefers the
/// encoded variable and ignores the other when both are set, as here.
fn rustdoc_flags(encoded: Option<String>, plain: Option<String>, css: &Path) -> String {
    let mut flags: Vec<String> = match (encoded, plain) {
        (Some(encoded), _) => encoded
            .split('\x1f')
            .filter(|flag| !flag.is_empty())
            .map(str::to_owned)
            .collect(),
        (None, Some(plain)) => plain.split_whitespace().map(str::to_owned).collect(),
        (None, None) => vec![],
    };
    flags.push("--extend-css".into());
    flags.push(css.display().to_string());
    flags.join("\x1f")
}

/// rustdoc's own stylesheet, whose name has a hash in it.
fn rustdoc_css(doc: &Path) -> Result<String> {
    let folder = doc.join("static.files");
    let entries =
        std::fs::read_dir(&folder).map_err(|e| format!("can't list {}: {e}", folder.display()))?;
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if name.starts_with("rustdoc-") && name.ends_with(".css") {
            return read(path);
        }
    }
    Err(format!("{} has no rustdoc-*.css", folder.display()))
}

/// The custom properties that a stylesheet sets and rustdoc's never names. rustdoc renames some
/// between versions, and a stylesheet that sets the old name changes nothing.
fn unknown_variables(css: &str, rustdoc: &str) -> Vec<String> {
    let known = variables(rustdoc, false);
    variables(css, true)
        .into_iter()
        .filter(|name| !known.contains(name))
        .collect()
}

/// The names of `--variables`, only those that are set if `set`, outside comments.
fn variables(css: &str, set: bool) -> BTreeSet<String> {
    let mut text = String::new();
    let mut rest = css;
    while let Some(start) = rest.find("/*") {
        text.push_str(&rest[..start]);
        rest = rest[start..]
            .split_once("*/")
            .map_or("", |(_, after)| after);
    }
    text.push_str(rest);
    let mut names = BTreeSet::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("--") {
        let after = &rest[start + 2..];
        let end = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
            .unwrap_or(after.len());
        let name = &after[..end];
        let sets = after[end..].trim_start().starts_with(':');
        if !name.is_empty() && (sets || !set) {
            names.insert(format!("--{name}"));
        }
        rest = &after[end..];
    }
    names
}

/// The engine's version: all crates share the one of the root `Cargo.toml`.
fn version() -> Result<String> {
    version_in(Path::new("."))
}

fn version_in(checkout: &Path) -> Result<String> {
    let root: toml::Table = read(checkout.join("Cargo.toml"))?
        .parse()
        .map_err(|e| format!("Cargo.toml: {e}"))?;
    root.get("workspace")
        .and_then(|w| w.get("package"))
        .and_then(|p| p.get("version"))
        .and_then(toml::Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "Cargo.toml has no workspace.package.version".into())
}

fn manifest(version: &str, commit: &str, date: &str) -> String {
    let manifest = json!({ "format": FORMAT, "version": version, "commit": commit, "date": date });
    format!("{manifest:#}\n")
}

/// The crates that a game uses: those in `crates/`, and `kepler-sdk`.
fn public_crates() -> Result<Vec<String>> {
    let text = output(
        "cargo",
        &["metadata", "--no-deps", "--locked", "--format-version", "1"],
    )?;
    let metadata: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut names = vec![];
    for package in metadata["packages"].as_array().into_iter().flatten() {
        let (Some(name), Some(manifest)) =
            (package["name"].as_str(), package["manifest_path"].as_str())
        else {
            continue;
        };
        let manifest = Path::new(manifest)
            .strip_prefix(&root)
            .unwrap_or(Path::new(manifest));
        if is_public(&inner_path(Path::new(""), manifest)?) {
            names.push(name.to_owned());
        }
    }
    names.sort();
    Ok(names)
}

fn is_public(manifest: &str) -> bool {
    manifest == "sdk/Cargo.toml"
        || (manifest.starts_with("crates/") && !manifest.contains("/tests/"))
}

/// A ustar archive of the files, all with the same time, for the same bytes on every machine.
fn tar(files: &BTreeMap<String, Vec<u8>>, time: u64) -> Result<Vec<u8>> {
    let mut out = vec![];
    for (path, bytes) in files {
        let mut header = [0u8; 512];
        let (prefix, name) = split_path(path)?;
        header[..name.len()].copy_from_slice(name.as_bytes());
        octal(&mut header[100..108], 0o644);
        octal(&mut header[108..116], 0);
        octal(&mut header[116..124], 0);
        octal(&mut header[124..136], bytes.len() as u64);
        octal(&mut header[136..148], time);
        header[156] = b'0';
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        header[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
        // The checksum counts its own field as spaces.
        header[148..156].fill(b' ');
        let sum: u64 = header.iter().map(|&b| u64::from(b)).sum();
        octal(&mut header[148..155], sum);
        header[155] = b' ';
        out.extend_from_slice(&header);
        out.extend_from_slice(bytes);
        out.resize(out.len().next_multiple_of(512), 0);
    }
    // Two empty blocks end an archive.
    out.resize(out.len() + 1024, 0);
    Ok(out)
}

/// A name of at most 100 bytes, and a prefix of at most 155 before a `/`.
fn split_path(path: &str) -> Result<(&str, &str)> {
    if path.len() <= 100 {
        return Ok(("", path));
    }
    path.char_indices()
        .filter(|&(i, c)| c == '/' && i <= 155 && path.len() - i - 1 <= 100)
        .map(|(i, _)| (&path[..i], &path[i + 1..]))
        .next()
        .ok_or_else(|| format!("{path} is too long for a tar archive"))
}

/// Octal digits that fill the field but its last byte, which stays 0.
fn octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    field[..digits].copy_from_slice(&text.as_bytes()[text.len() - digits..]);
}

/// Gzip without a name or a time, so that the bytes depend only on the data.
fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 9));
    out.extend(crc32fast::hash(data).to_le_bytes());
    out.extend((data.len() as u32).to_le_bytes());
    out
}

/// `cargo xtask docs --versions <releases.json>`: prints `versions.json` from what
/// `gh api --paginate repos/<repo>/releases` gave.
pub fn versions(releases: &Path) -> Result {
    let text = read(releases)?;
    println!("{:#}", versions_json(&text)?);
    Ok(())
}

/// A version as semver orders it: numbers first, and a pre-release before its release.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Semver {
    numbers: [u64; 3],
    /// Empty for a release, which sorts after each pre-release by the flag.
    release: bool,
    pre: Vec<Identifier>,
}

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Identifier {
    /// Numbers come before words.
    Number(u64),
    Word(String),
}

fn semver(text: &str) -> Option<Semver> {
    let text = text.split('+').next()?;
    let (core, pre) = match text.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (text, None),
    };
    let mut numbers = [0; 3];
    let mut parts = core.split('.');
    for number in &mut numbers {
        let part = parts.next()?;
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => vec![],
        Some(pre) => pre
            .split('.')
            .map(|id| match id.parse() {
                Ok(n) if id.bytes().all(|b| b.is_ascii_digit()) => Some(Identifier::Number(n)),
                _ if !id.is_empty() => Some(Identifier::Word(id.to_owned())),
                _ => None,
            })
            .collect::<Option<_>>()?,
    };
    Some(Semver {
        numbers,
        release: pre.is_empty(),
        pre,
    })
}

fn versions_json(releases: &str) -> Result<Value> {
    let mut all = vec![];
    for value in serde_json::Deserializer::from_str(releases).into_iter::<Value>() {
        let value = value.map_err(|e| format!("the releases aren't JSON: {e}"))?;
        flatten(value, &mut all);
    }
    let mut versions = vec![];
    for release in all {
        if release["draft"].as_bool() == Some(true) {
            continue;
        }
        let Some(tag) = release["tag_name"].as_str() else {
            return Err("a release has no tag_name".into());
        };
        let version = tag.strip_prefix('v').unwrap_or(tag);
        let name = format!("kepler-docs-{version}.tar.gz");
        let Some(asset) = release["assets"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|a| a["name"].as_str() == Some(name.as_str()))
        else {
            // From before there were bundles.
            continue;
        };
        let Some(order) = semver(version) else {
            return Err(format!(
                "release {tag} has {name}, but {version} isn't a version"
            ));
        };
        let sha256 = asset["digest"]
            .as_str()
            .and_then(|d| d.strip_prefix("sha256:"))
            .ok_or_else(|| format!("{name} of {tag} has no sha256 digest"))?;
        let size = asset["size"]
            .as_u64()
            .ok_or_else(|| format!("{name} of {tag} has no size"))?;
        let entry = json!({
            "version": version,
            "tag": tag,
            "prerelease": release["prerelease"].as_bool().unwrap_or(false),
            "date": release["published_at"],
            "url": asset["browser_download_url"],
            "sha256": sha256,
            "size": size,
        });
        versions.push((order, entry));
    }
    versions.sort_by(|a, b| b.0.cmp(&a.0));
    let latest = versions
        .iter()
        .find(|(order, entry)| order.release && entry["prerelease"] == false)
        .map(|(_, entry)| entry["version"].clone())
        .unwrap_or(Value::Null);
    let list: Vec<Value> = versions.into_iter().map(|(_, entry)| entry).collect();
    Ok(json!({ "format": FORMAT, "latest": latest, "versions": list }))
}

/// `gh api --paginate` prints one array per page, and `--slurp` an array of them.
fn flatten(value: Value, into: &mut Vec<Value>) {
    match value {
        Value::Array(items) => items.into_iter().for_each(|item| flatten(item, into)),
        release => into.push(release),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn guide(pages: &[(&str, &str)]) -> BTreeMap<String, Vec<u8>> {
        let mut files: BTreeMap<String, Vec<u8>> = pages
            .iter()
            .map(|(path, text)| ((*path).to_owned(), text.as_bytes().to_vec()))
            .collect();
        files.entry("nav.json".into()).or_insert_with(|| {
            br#"{"sections": [{"id": "start", "title": "Getting started"}]}"#.to_vec()
        });
        files
    }

    const INDEX: &str =
        "---\ntitle: Start\norder: 1\nsection: start\n---\n\n# Start\n\n## Two words\n";

    fn page_with(body: &str) -> String {
        format!("---\ntitle: Other\norder: 2\nsection: start\n---\n{body}")
    }

    #[test]
    fn the_guide_of_this_repository_passes() {
        // Tests run in the folder of the crate.
        let problems = guide_problems(&read_guide(&Path::new("..").join(GUIDE)).unwrap());
        assert!(problems.is_empty(), "{}", problems.join("\n"));
    }

    #[test]
    fn a_good_guide_passes() {
        let other = page_with(
            "See [start](start.md), [two](start.md#two-words), [here](#a), [web](https://x.y).\n\n# A\n\n:::note\nHi\n:::\n",
        );
        let files = guide(&[
            ("start.md", INDEX),
            ("sub/other.md", &other.replace("start.md", "../start.md")),
        ]);
        assert_eq!(guide_problems(&files), Vec::<String>::new());
    }

    #[test]
    fn front_matter_must_be_complete_and_known() {
        assert!(page("# no front\n").is_err());
        assert!(page("---\ntitle: A\norder: 1\nsection: start\n").is_err());
        let err = |head: &str| front(head).unwrap_err();
        assert!(err("title: A\norder: 1\n").contains("`section`"));
        assert!(err("title: A\norder: one\nsection: s\n").contains("whole number"));
        assert!(err("title: A\norder: 1\nsection: s\nauthor: me\n").contains("`author`"));
        assert!(err("title: A\ntitle: B\norder: 1\nsection: s\n").contains("twice"));
        assert!(err("title: \"\"\norder: 1\nsection: s\n").contains("`title`"));
        assert!(err("just words\n").contains("key: value"));
        assert_eq!(
            front("title: \"A: b\"\norder: 3\nsection: 'start'\n").unwrap(),
            Front {
                title: "A: b".into(),
                order: 3,
                section: "start".into()
            }
        );
    }

    #[test]
    fn sections_must_match_nav() {
        let lone = INDEX.replace("section: start", "section: elsewhere");
        let problems = guide_problems(&guide(&[("start.md", &lone)]));
        assert!(
            problems
                .iter()
                .any(|p| p.contains("`elsewhere` isn't in nav.json")),
            "{problems:?}"
        );
        assert!(
            problems.iter().any(|p| p.contains("`start` has no page")),
            "{problems:?}"
        );

        let twice = INDEX.replace("Start", "Again");
        let problems = guide_problems(&guide(&[("start.md", INDEX), ("again.md", &twice)]));
        assert!(
            problems.iter().any(|p| p.contains("order 1")),
            "{problems:?}"
        );
    }

    #[test]
    fn nav_must_be_well_formed() {
        assert!(nav_sections(b"[]").unwrap_err().contains("sections"));
        assert!(nav_sections(b"{").unwrap_err().contains("JSON"));
        assert!(
            nav_sections(br#"{"sections": [{"id": "a"}]}"#)
                .unwrap_err()
                .contains("title")
        );
        assert!(nav_sections(br#"{"sections": [{"id": "A b", "title": "x"}]}"#).is_err());
        let twice = br#"{"sections": [{"id": "a", "title": "x"}, {"id": "a", "title": "y"}]}"#;
        assert!(nav_sections(twice).unwrap_err().contains("twice"));
        let mut files = guide(&[("start.md", INDEX)]);
        files.remove("nav.json");
        assert!(
            guide_problems(&files)
                .iter()
                .any(|p| p.contains("nav.json is missing"))
        );
    }

    #[test]
    fn broken_links_are_found_with_their_line() {
        let other = page_with(
            "\n[gone](gone.md)\n[out](../../README.md)\n[bad](start.md#nowhere)\n[root](/start.md)\n[here](#nothing)\n",
        );
        let problems = guide_problems(&guide(&[("start.md", INDEX), ("other.md", &other)]));
        let wanted = [
            "other.md:7: link `gone.md` names docs/guide/gone.md",
            "other.md:8: link `../../README.md` leaves",
            "other.md:9: link `start.md#nowhere` names no heading",
            "other.md:10: link `/start.md` starts at the root",
            "other.md:11: link `#nothing` names no heading",
        ];
        for want in wanted {
            assert!(
                problems.iter().any(|p| p.contains(want)),
                "{want} in {problems:?}"
            );
        }
        assert_eq!(problems.len(), wanted.len(), "{problems:?}");
    }

    #[test]
    fn code_holds_no_links() {
        let body = "`[a](gone.md)` and ``[b](gone.md)``\n\n```md\n[c](gone.md)\n```\n\n~~~~\n```\n[d](gone.md)\n~~~~\n";
        assert_eq!(links(body), vec![]);
    }

    #[test]
    fn links_come_in_several_forms() {
        let body = "[a](a.md \"title\") ![p](p.png) [b](<b c.md>) [w](f(x).md)\n[ref]: <r.md>\n<a href=\"h.md\">h</a>\n";
        let targets: Vec<String> = links(body).into_iter().map(|(_, t)| t).collect();
        assert_eq!(
            targets,
            ["a.md", "p.png", "b c.md", "f(x).md", "r.md", "h.md"]
        );
    }

    #[test]
    fn anchors_follow_github() {
        let found = anchors(
            "# The `hub`: who writes?\n## Two\n## Two\n####### seven\n#tag\n    # code\n## [Link](x.md) here\n",
        );
        let want: BTreeSet<String> = ["the-hub-who-writes", "two", "two-1", "link-here"]
            .map(String::from)
            .into();
        assert_eq!(found, want);
    }

    #[test]
    fn a_link_to_a_picture_needs_no_anchor() {
        let files = guide(&[("start.md", INDEX), ("p.png", "")]);
        let anchors = BTreeMap::new();
        assert!(resolve("start.md", "p.png", &files, &anchors).is_ok());
        assert!(
            resolve("start.md", "p.png#x", &files, &anchors)
                .unwrap_err()
                .contains("isn't a page")
        );
        assert!(
            resolve("start.md", "", &files, &anchors)
                .unwrap_err()
                .contains("empty")
        );
        assert!(resolve("start.md", "mailto:a@b.c", &files, &anchors).is_ok());
    }

    #[test]
    fn callouts_open_and_close() {
        assert_eq!(
            callouts(":::note\na\n:::\n\n:::warning Careful\nb\n:::\n"),
            vec![]
        );
        let problems = |body| {
            callouts(body)
                .into_iter()
                .map(|(_, p)| p)
                .collect::<Vec<_>>()
        };
        assert!(problems(":::tip\na\n:::\n")[0].contains("only :::note"));
        assert!(problems(":::note\na\n")[0].contains("no closing"));
        assert!(problems(":::\n")[0].contains("closes no callout"));
        assert!(problems(":::note\n:::warning\n:::\n")[0].contains("inside"));
        assert_eq!(problems("```\n:::tip\n```\n"), Vec::<String>::new());
    }

    #[test]
    fn a_page_that_isnt_text_is_a_problem() {
        let mut files = guide(&[("start.md", INDEX)]);
        files.insert("bad.md".into(), vec![0xff]);
        assert!(
            guide_problems(&files)
                .iter()
                .any(|p| p.contains("bad.md: isn't UTF-8"))
        );
    }

    #[test]
    fn a_stylesheet_may_only_set_variables_that_rustdoc_uses() {
        let rustdoc = ":root{--main-color:black;--link-color:blue}a{color:var(--link-color)}";
        let css = "/* --old-color: x; */ :root { --main-color: #000; --old-color: #111; } a { color: var(--gone); }";
        assert_eq!(unknown_variables(css, rustdoc), ["--old-color"]);
        assert_eq!(
            unknown_variables(":root{--link-color:red}", rustdoc),
            Vec::<String>::new()
        );
    }

    #[test]
    fn rustdoc_css_is_found_by_its_name() {
        let folder = std::env::temp_dir().join(format!("kepler-docs-test-{}", std::process::id()));
        let statics = folder.join("static.files");
        std::fs::create_dir_all(&statics).unwrap();
        assert!(
            rustdoc_css(&folder)
                .unwrap_err()
                .contains("no rustdoc-*.css")
        );
        std::fs::write(statics.join("normalize-1.css"), "n").unwrap();
        std::fs::write(statics.join("rustdoc-0a1b.css"), "r").unwrap();
        assert_eq!(rustdoc_css(&folder).unwrap(), "r");
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(rustdoc_css(&folder).is_err());
    }

    #[test]
    fn public_crates_are_those_of_crates_and_the_sdk() {
        assert!(is_public("crates/sim/ecs/Cargo.toml"));
        assert!(is_public("sdk/Cargo.toml"));
        assert!(!is_public(
            "crates/author/cook/tests/scripts/good/Cargo.toml"
        ));
        assert!(!is_public("sdk/examples/combat/Cargo.toml"));
        assert!(!is_public("apps/kepler/Cargo.toml"));
    }

    #[test]
    fn this_repository_has_a_version() {
        assert!(semver(&version_in(Path::new("..")).unwrap()).is_some());
    }

    #[test]
    fn the_manifest_names_format_version_commit_and_date() {
        let manifest: Value =
            serde_json::from_str(&manifest("1.2.3", "abc", "2026-12-29T10:00:00Z")).unwrap();
        assert_eq!(
            manifest,
            json!({"format": 1, "version": "1.2.3", "commit": "abc", "date": "2026-12-29T10:00:00Z"})
        );
    }

    /// Reads back what `tar` wrote, as a tar program would.
    fn untar(archive: &[u8]) -> Vec<(String, u64, Vec<u8>)> {
        let mut entries = vec![];
        let mut at = 0;
        while archive[at] != 0 {
            let header = &archive[at..at + 512];
            let text = |range: std::ops::Range<usize>| {
                String::from_utf8(
                    header[range]
                        .iter()
                        .copied()
                        .take_while(|&b| b != 0)
                        .collect(),
                )
                .unwrap()
            };
            let number = |range| u64::from_str_radix(text(range).trim(), 8).unwrap();
            let sum: u64 = header
                .iter()
                .enumerate()
                .map(|(i, &b)| {
                    if (148..156).contains(&i) {
                        32
                    } else {
                        u64::from(b)
                    }
                })
                .sum();
            assert_eq!(number(148..156), sum);
            assert_eq!(&header[257..263], b"ustar\0");
            let prefix = text(345..500);
            let name = text(0..100);
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let size = number(124..136) as usize;
            let body = archive[at + 512..at + 512 + size].to_vec();
            entries.push((path, number(136..148), body));
            at += 512 + size.next_multiple_of(512);
        }
        assert!(archive[at..].iter().all(|&b| b == 0) && archive.len() - at >= 1024);
        entries
    }

    #[test]
    fn tar_keeps_paths_bytes_and_time() {
        let long = format!("api/{}/{}.html", "a".repeat(120), "b".repeat(90));
        let files: BTreeMap<String, Vec<u8>> = [
            ("manifest.json".to_owned(), b"{}".to_vec()),
            (long.clone(), vec![7; 1000]),
        ]
        .into();
        let entries = untar(&tar(&files, 1_767_000_000).unwrap());
        assert_eq!(
            entries,
            vec![
                (long, 1_767_000_000, vec![7; 1000]),
                ("manifest.json".to_owned(), 1_767_000_000, b"{}".to_vec()),
            ]
        );
    }

    #[test]
    fn tar_refuses_a_path_it_cant_hold() {
        let files: BTreeMap<String, Vec<u8>> = [("a".repeat(101), vec![])].into();
        assert!(tar(&files, 0).unwrap_err().contains("too long"));
        assert_eq!(split_path("x/y").unwrap(), ("", "x/y"));
    }

    #[test]
    fn gzip_is_readable_and_the_same_each_time() {
        let data = b"kepler ".repeat(100);
        let packed = gzip(&data);
        assert_eq!(packed, gzip(&data));
        assert_eq!(&packed[..4], &[0x1f, 0x8b, 8, 0]);
        let body = &packed[10..packed.len() - 8];
        assert_eq!(miniz_oxide::inflate::decompress_to_vec(body).unwrap(), data);
        let tail = &packed[packed.len() - 8..];
        assert_eq!(tail[..4], crc32fast::hash(&data).to_le_bytes());
        assert_eq!(tail[4..], (data.len() as u32).to_le_bytes());
    }

    #[test]
    fn semver_orders_releases_after_their_pre_releases() {
        let order = [
            "0.9.0",
            "1.0.0-alpha",
            "1.0.0-alpha.1",
            "1.0.0-alpha.beta",
            "1.0.0-beta.2",
            "1.0.0-beta.11",
            "1.0.0",
            "1.0.1",
            "1.10.0",
        ];
        let parsed: Vec<Semver> = order.iter().map(|v| semver(v).unwrap()).collect();
        assert!(parsed.windows(2).all(|w| w[0] < w[1]), "{parsed:?}");
        for bad in [
            "1.0",
            "1.0.0.0",
            "a.b.c",
            "1.0.0-",
            "1.0.0-a..b",
            "",
            "1..0",
        ] {
            assert_eq!(semver(bad), None, "{bad}");
        }
        assert_eq!(semver("1.2.3+build"), semver("1.2.3"));
    }

    #[test]
    fn a_stylesheet_path_with_a_space_stays_one_argument() {
        let css = Path::new("/home/a b/kepler/docs/guide/rustdoc.css");
        assert_eq!(
            rustdoc_flags(None, None, css),
            "--extend-css\x1f/home/a b/kepler/docs/guide/rustdoc.css"
        );
        assert_eq!(
            rustdoc_flags(None, Some(" -D  warnings ".into()), css),
            "-D\x1fwarnings\x1f--extend-css\x1f/home/a b/kepler/docs/guide/rustdoc.css"
        );
        // The encoded flags win, as in cargo, and their own spaces stay.
        assert_eq!(
            rustdoc_flags(Some("--cfg\x1fx y".into()), Some("-D warnings".into()), css),
            "--cfg\x1fx y\x1f--extend-css\x1f/home/a b/kepler/docs/guide/rustdoc.css"
        );
        assert_eq!(
            rustdoc_flags(Some(String::new()), None, css),
            "--extend-css\x1f/home/a b/kepler/docs/guide/rustdoc.css"
        );
    }

    /// Three tags during one build: a workflow-wide concurrency group keeps only one pending
    /// run, so the second tag would never get its bundle (#644).
    #[test]
    fn every_tag_gets_its_bundle_and_a_newer_index() {
        let yml = include_str!("../../.github/workflows/release.yml");
        let (top, jobs) = yml.split_once("\njobs:\n").expect("release.yml has jobs");
        assert!(!top.contains("concurrency:"), "{top}");
        let (docs, index) = jobs.split_once("\n  index:\n").expect("an index job");
        assert!(!docs.contains("concurrency:"), "{docs}");
        assert!(docs.contains("cargo xtask docs --extend-css"), "{docs}");
        assert!(docs.contains("gh release upload"), "{docs}");
        assert!(index.contains("needs: docs"), "{index}");
        assert!(
            index.contains("concurrency:\n      group: release-index\n"),
            "{index}"
        );
        assert!(index.contains("cancel-in-progress: false"), "{index}");
        assert!(index.contains("cargo xtask docs --versions"), "{index}");
    }

    /// GitHub may mark a regular release latest, also `v1.2.0-rc.1`.
    #[test]
    fn a_version_with_a_dash_is_a_prerelease() {
        let yml = include_str!("../../.github/workflows/release.yml");
        assert!(
            yml.contains("case \"${VERSION%%+*}\" in *-*) prerelease=--prerelease ;; esac"),
            "{yml}"
        );
        assert!(
            yml.contains("gh release create \"$TAG\" --verify-tag --generate-notes $prerelease"),
            "{yml}"
        );
    }

    fn release(tag: &str, prerelease: bool, docs: bool) -> Value {
        let version = tag.trim_start_matches('v');
        let mut assets = vec![json!({"name": "other.zip", "size": 1})];
        if docs {
            assets.push(json!({
                "name": format!("kepler-docs-{version}.tar.gz"),
                "size": 1234,
                "digest": format!("sha256:{}", "ab".repeat(32)),
                "browser_download_url": format!("https://example.com/{tag}.tar.gz"),
            }));
        }
        json!({"tag_name": tag, "draft": false, "prerelease": prerelease, "published_at": "2027-01-01T00:00:00Z", "assets": assets})
    }

    #[test]
    fn versions_list_each_bundle_newest_first_with_the_latest_release() {
        let page1 = json!([
            release("v0.2.0", false, true),
            release("v0.3.0-rc.1", true, true)
        ]);
        let mut draft = release("v0.4.0", false, true);
        draft["draft"] = json!(true);
        let page2 = json!([
            release("v0.1.0", false, false),
            release("legacy-cpp", false, false),
            draft,
            release("v0.10.0", false, true)
        ]);
        let versions = versions_json(&format!("{page1}\n{page2}")).unwrap();
        assert_eq!(versions["format"], 1);
        assert_eq!(versions["latest"], "0.10.0");
        let listed: Vec<&str> = versions["versions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v["version"].as_str().unwrap())
            .collect();
        assert_eq!(listed, ["0.10.0", "0.3.0-rc.1", "0.2.0"]);
        let first = &versions["versions"][0];
        assert_eq!(first["sha256"], "ab".repeat(32));
        assert_eq!(first["size"], 1234);
        assert_eq!(first["tag"], "v0.10.0");
        assert_eq!(first["url"], "https://example.com/v0.10.0.tar.gz");
    }

    #[test]
    fn versions_without_a_release_have_no_latest() {
        let slurped = json!([[release("v1.0.0-beta.1", true, true)]]);
        let versions = versions_json(&slurped.to_string()).unwrap();
        assert_eq!(versions["latest"], Value::Null);
        assert_eq!(versions["versions"].as_array().unwrap().len(), 1);
        assert_eq!(versions_json("[]").unwrap()["versions"], json!([]));
    }

    #[test]
    fn versions_refuse_what_they_cant_trust() {
        let mut no_digest = release("v1.0.0", false, true);
        no_digest["assets"][1]["digest"] = Value::Null;
        assert!(
            versions_json(&json!([no_digest]).to_string())
                .unwrap_err()
                .contains("sha256")
        );
        let mut no_size = release("v1.0.0", false, true);
        no_size["assets"][1]["size"] = Value::Null;
        assert!(
            versions_json(&json!([no_size]).to_string())
                .unwrap_err()
                .contains("size")
        );
        let odd = release("vnext", false, true);
        assert!(
            versions_json(&json!([odd]).to_string())
                .unwrap_err()
                .contains("isn't a version")
        );
        assert!(
            versions_json(&json!([{"draft": false}]).to_string())
                .unwrap_err()
                .contains("tag_name")
        );
        assert!(versions_json("{").unwrap_err().contains("JSON"));
    }
}
