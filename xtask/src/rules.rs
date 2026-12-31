//! Rules that a compiler can't check.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use proc_macro2::{Ident, TokenStream, TokenTree};

use crate::{
    Result, changes, docs, genres, loosening, mutants, review,
    run::{output, read},
    sleeps,
    tools::hex_sha256,
    unsafes,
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
    mutations(&mut problems)?;
    corpora(&mut problems)?;
    changes::check(&mut problems)?;
    docs::check(&mut problems)?;
    loosening::check(&mut problems)?;
    review::check(&mut problems)?;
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
        // Another workspace, such as `fuzz/`, has the same lints.
        if text.contains("[workspace]\n") && !text.contains(table.join("\n").trim()) {
            problems.push(format!(
                "{}: the lints differ from gates/rules/lints.toml",
                file.display()
            ));
        }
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
    let mut exceptions = Exceptions::parse(&read("gates/rules/exceptions.txt")?)?;
    for file in files(&["crates/sim/*.rs", "gates/scenes/*.rs"])? {
        for (line, problem) in
            in_source(&read(&file)?).map_err(|e| format!("{}: {e}", file.display()))?
        {
            if !exceptions.take(&file, &problem.code()) {
                problems.push(format!("{}:{line}: {}", file.display(), problem.text()));
            }
        }
    }
    let mut all = vec![];
    for file in files(&["*.rs"])? {
        let text = read(&file)?;
        all.push((file, text));
    }
    let crates: Vec<PathBuf> = files(&["*Cargo.toml"])?
        .iter()
        .filter_map(|manifest| Some(manifest.parent()?.to_owned()))
        .collect();
    let list = unsafes::parse(&read(unsafes::LIST)?)?;
    unsafes::check(&list, &all, &crates, problems)?;
    for (file, sleeps) in sleeps::in_tests(&all)? {
        for (line, function) in sleeps {
            if !exceptions.take(&file, &format!("{SLEEP}{function}")) {
                problems.push(format!(
                    "{}:{line}: a test doesn't sleep, as a busy machine turns it red. Wait for the \
                     event, such as a message in a channel",
                    file.display()
                ));
            }
        }
    }
    for file in files(&["gates/*.rs"])? {
        let tokens = read(&file)?.parse();
        let tokens = tokens.map_err(|e| format!("{}: not Rust: {e}", file.display()))?;
        for line in built_paths(tokens) {
            problems.push(format!(
                "{}:{line}: this is the folder of the checkout that built it, maybe another one. \
                 Use `std::env::var(\"CARGO_MANIFEST_DIR\")`",
                file.display()
            ));
        }
    }
    genre_leaks(&mut exceptions, problems)?;
    let (sleeps, others) = exceptions.unused();
    problems.extend(
        others
            .iter()
            .map(|key| format!("gates/rules/exceptions.txt: not needed: {key}")),
    );
    // Only the owner can change that file. Whoever takes a sleep out shouldn't wait for that.
    for key in sleeps {
        println!("gates/rules/exceptions.txt: not needed any more: {key}");
    }
    Ok(())
}

/// The engine holds no game: no dependency on `games/` or `blocks/`, no reading their files, and no
/// word of one game or genre in `crates/` or `apps/`, beyond the leaks that are listed.
fn genre_leaks(exceptions: &mut Exceptions, problems: &mut Vec<String>) -> Result {
    let mut texts = vec![];
    for file in files(&["crates", "apps"])? {
        // A picture or a model holds no words.
        if let Ok(text) = std::fs::read_to_string(&file) {
            texts.push((file, text));
        }
    }
    let manifests: Vec<_> = texts
        .iter()
        .filter(|(file, _)| file.ends_with("Cargo.toml"))
        .cloned()
        .collect();
    let mut games = vec![];
    for file in files(&["games/*Cargo.toml", "blocks/*Cargo.toml"])? {
        let text = read(&file)?;
        games.push((file, text));
    }
    let packages = genres::Packages::new(&read("Cargo.toml")?, &games)?;
    let words = genres::parse_words(&read(genres::WORDS)?);
    let tree = genres::Tree {
        packages: &packages,
        manifests: &manifests,
        files: &texts,
        words: &words,
    };
    let found = tree.leaks(|file, code| exceptions.take(file, code))?;
    let list = read(genres::LEAKS)?;
    let (more, lower) = genres::compare(&found, &genres::parse_leaks(&list)?);
    problems.extend(more);
    if let Some(lower) = lower {
        let text = genres::show_leaks(&genres::comment(&list), &lower);
        std::fs::write(genres::LEAKS, text).map_err(|e| format!("{}: {e}", genres::LEAKS))?;
        // Else the next change could bring them back.
        problems.push(format!(
            "{}: fewer leaks now. This run wrote the lower counts: commit the file",
            genres::LEAKS
        ));
    }
    Ok(())
}

/// How `exceptions.txt` names a sleep, before the function that it is in.
const SLEEP: &str = "sleep ";

/// How often each line of `exceptions.txt` is there: one line allows one place.
struct Exceptions(BTreeMap<String, usize>);

impl Exceptions {
    fn parse(list: &str) -> Result<Self> {
        let mut all = BTreeMap::new();
        for line in list
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
        {
            let (what, _) = line
                .split_once(" # ")
                .ok_or_else(|| format!("gates/rules/exceptions.txt: no reason: {line}"))?;
            *all.entry(what.trim().to_owned()).or_default() += 1;
        }
        Ok(Self(all))
    }

    /// Whether this is an exception. Each line counts once.
    fn take(&mut self, file: &Path, code: &str) -> bool {
        let left = self.0.get_mut(&format!("{} {code}", file.display()));
        left.is_some_and(|left| {
            let is_one = *left > 0;
            *left = left.saturating_sub(1);
            is_one
        })
    }

    /// The lines that nothing took: the sleeps, and all others.
    fn unused(self) -> (Vec<String>, Vec<String>) {
        let left = self.0.into_iter().filter(|(_, left)| *left > 0);
        left.map(|(key, _)| key).partition(|key| {
            key.split_once(' ')
                .is_some_and(|(_, code)| code.starts_with(SLEEP))
        })
    }
}

/// The lines with `env!("CARGO_MANIFEST_DIR")`. Checkouts can share a build folder, and then a gate
/// that one of them built would test the files of another.
fn built_paths(tokens: TokenStream) -> Vec<usize> {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut found = vec![];
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => found.extend(built_paths(group.stream())),
            TokenTree::Ident(word) if ["env", "option_env"].contains(&name(word).as_str()) => {
                if let [mark, TokenTree::Group(group), ..] = &tokens[at + 1..]
                    && is_mark(mark, '!')
                    && group.stream().to_string().contains("CARGO_MANIFEST_DIR")
                {
                    found.push(word.span().start().line);
                }
            }
            _ => {}
        }
    }
    found
}

/// A killed run of the mutants leaves its last change in the code.
fn mutations(problems: &mut Vec<String>) -> Result {
    for file in files(&["*.rs"])? {
        if let Some(line) = mutation(&read(&file)?) {
            let (file, undo) = (file.display(), mutants::UNDO);
            problems.push(format!("{file}:{line}: a mutation is still here. {undo}"));
        }
    }
    Ok(())
}

/// The line of the first one.
fn mutation(text: &str) -> Option<usize> {
    let at = text.lines().position(|l| l.contains(mutants::MARK))?;
    Some(at + 1)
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

#[derive(Clone, Debug, PartialEq, Eq)]
enum Problem {
    Allow,
    /// With its name, so that an exception for one doesn't cover another.
    Static(String),
    Skip,
}

impl Problem {
    /// How `exceptions.txt` names it.
    fn code(&self) -> String {
        match self {
            Self::Allow => "allow".into(),
            Self::Static(name) => format!("static {name}"),
            Self::Skip => "skip".into(),
        }
    }

    fn text(&self) -> &'static str {
        match self {
            Self::Allow => "this turns off a determinism lint",
            // Its type can hide a lock or a cell behind any name, so no static is fine.
            Self::Static(_) => {
                "a snapshot misses state in a `static`. Keep it in the world, or use a `const`"
            }
            Self::Skip => "a snapshot can't hold a type with this serde attribute",
        }
    }
}

/// The problems in a source file, with their lines. It reads tokens, not Rust, so it's strict: it
/// also sees code in macros, and refuses a `$name` where it could hide a problem.
fn in_source(text: &str) -> Result<Vec<(usize, Problem)>> {
    let tokens = text.parse().map_err(|e| format!("not Rust: {e}"))?;
    let mut found = vec![];
    scan(tokens, &mut found);
    Ok(found)
}

fn scan(tokens: TokenStream, found: &mut Vec<(usize, Problem)>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();
    let mut at = 0;
    while let Some(token) = tokens.get(at) {
        let before = at.checked_sub(1).map(|at| &tokens[at]);
        let after_mark = |mark| before.is_some_and(|t| is_mark(t, mark));
        at += 1;
        let word = match token {
            TokenTree::Group(group) => {
                scan(group.stream(), found);
                continue;
            }
            TokenTree::Ident(word) => word,
            _ => continue,
        };
        // What is in the parentheses after the word.
        let inside = match tokens.get(at) {
            Some(TokenTree::Group(group)) => words(group.stream()),
            _ => vec![],
        };
        let has = |wanted: &[&str]| inside.iter().any(|w| wanted.contains(&w.as_str()));
        let is_lint = |w: &String| w.starts_with("disallowed_");
        let problem = match name(word).as_str() {
            // `option.expect(all)` isn't an attribute.
            "allow" | "expect" | "warn"
                if !after_mark('.')
                    && (has(&["all", "style", "warnings", "$"]) || inside.iter().any(is_lint)) =>
            {
                // One problem, however many lints it names.
                at += 1;
                Problem::Allow
            }
            // A macro can put it into an attribute.
            name if name.starts_with("disallowed_") => Problem::Allow,
            "serde" if has(&SERDE) || has(&["$"]) => Problem::Skip,
            // `&'static str` isn't an item, and `r#static` is a name.
            "static" if word == "static" && !after_mark('\'') => {
                // With `mut`, or the `ref` of `lazy_static`.
                let named = tokens[at..].iter().find_map(|token| match token {
                    TokenTree::Ident(word) => Some(name(word)).filter(|w| w != "mut" && w != "ref"),
                    _ => None,
                });
                Problem::Static(named.unwrap_or_default())
            }
            _ => continue,
        };
        found.push((word.span().start().line, problem));
    }
}

pub fn is_mark(token: &TokenTree, mark: char) -> bool {
    matches!(token, TokenTree::Punct(p) if p.as_char() == mark)
}

/// `r#allow` means `allow`.
pub fn name(word: &Ident) -> String {
    let word = word.to_string();
    word.strip_prefix("r#").map_or(word.clone(), str::to_owned)
}

/// All words, also in groups, and a `$` for each part that a macro fills in.
fn words(tokens: TokenStream) -> Vec<String> {
    let mut found = vec![];
    for token in tokens {
        match token {
            TokenTree::Group(group) => found.extend(words(group.stream())),
            TokenTree::Ident(word) => found.push(name(&word)),
            TokenTree::Punct(mark) if mark.as_char() == '$' => found.push("$".into()),
            _ => {}
        }
    }
    found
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

    fn codes(text: &str) -> Vec<(usize, String)> {
        in_source(text)
            .unwrap()
            .iter()
            .map(|(line, p)| (*line, p.code().split(' ').next().unwrap().into()))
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
            // Nothing here says that it can change.
            ("static NEXT: Counter = Counter::new(0);", "static"),
            ("static NEXT: std::sync::Once = f();", "static"),
            ("static NAMES: [&str; 2] = [\"a\", \"b\"];", "static"),
            (
                "thread_local! { static X: Slot = const { f() }; }",
                "static",
            ),
            ("unsafe extern \"C\" { safe static X: u8; }", "static"),
            ("fn f() { static X: u8 = 0; }", "static"),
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
            assert_eq!(codes(text), [(1, expected.into())], "{text}");
        }
        // Between any two tokens, and in a macro.
        for (text, expected) in [
            ("static@mut@X: u8 = 0;", "static"),
            ("static@X:@Mutex<u8> = f();", "static"),
            ("static X: ([u8; 2],@Mutex<u8>) = f();", "static"),
            ("static X: r#Mutex<u8> = f();", "static"),
            ("static X: &dyn A<B = Mutex<u8>> = f();", "static"),
            ("static X: Alias = Alias(Mutex::new(1));", "static"),
            ("m! {@static@ref X:@Mutex<u8> = f(); }", "static"),
            (
                "macro_rules! m { ($t:ty) => { static@X: $t = f(); } }",
                "static",
            ),
            ("#@[@allow@(@clippy@::@disallowed_types@)@]", "allow"),
            ("#[r#allow(clippy::r#disallowed_types)]", "allow"),
            (
                "#[allow(clippy::disallowed_types, clippy::disallowed_methods)]",
                "allow",
            ),
            ("m!(allow@(warnings));", "allow"),
            ("m!(clippy::disallowed_types);", "allow"),
            ("macro_rules! m { ($l:path) => { #[allow($l)] } }", "allow"),
            ("#@[@serde@(@default@,@skip@)@]", "skip"),
            ("m!(serde@(skip));", "skip"),
            ("macro_rules! m { ($a:meta) => { #[serde($a)] } }", "skip"),
        ] {
            for space in [" ", "\t", "\r\n", "/**/", " // a comment\n    "] {
                let text = text.replace('@', space);
                let found: Vec<_> = codes(&text).iter().map(|(_, code)| code.clone()).collect();
                assert_eq!(found, [expected], "{text}");
            }
        }
        for before in [
            "\n/* a /* b */\n */",
            "\"\\\"//\"\n\n",
            "r#\"\"/*\n\"#\n",
            "'\"'\n\n",
            "b\"\n\\\\\"\n",
        ] {
            let text = format!("{before} static mut X: u8 = 0;");
            assert_eq!(codes(&text), [(3, "static".into())], "{text}");
        }
    }

    #[test]
    fn leaves_the_rest_alone() {
        for text in [
            "#[allow(clippy::cast_precision_loss)] // Small integers.",
            "#[cfg(all(test, unix))]",
            "const NAME: &'static str = \"x\";",
            "fn f<T: Send + 'static>(x: &'static str) {}",
            "// #[allow(clippy::disallowed_types)]",
            "/* static mut X */",
            "let x = items.iter().skip(1);",
            "#[serde(rename = \"skip\")]",
            "#[serde(rename_all = \"tag\")]",
            "#[serde(default)] skip: u8",
            "/// #[allow(warnings)] static mut X\nstruct A;",
            "let x = y.expect(all);",
            "const X: &'static Mutex<u8> = f();",
            "let r#static = Mutex::new(1);",
            "macro_rules! m { ($(#[$m:meta])*) => { $(#[$m])* struct A; } }",
            "let x = r##\"#[serde(skip)] \"# static mut\"##;",
        ] {
            assert_eq!(codes(text), [], "{text}");
        }
    }

    #[test]
    fn an_exception_covers_one_static() {
        for (text, name) in [
            ("static A: Once = f();", "static A"),
            ("static mut A: u8 = 0;", "static A"),
            ("lazy_static! { static ref A: B = f(); }", "static A"),
        ] {
            assert_eq!(in_source(text).unwrap()[0].1.code(), name);
        }
    }

    #[test]
    fn a_gate_asks_for_its_folder_when_it_runs() {
        let lines = |text: &str| built_paths(text.parse().unwrap());
        assert_eq!(lines("fn f() {\n env!(\"CARGO_MANIFEST_DIR\"); }"), [2]);
        assert_eq!(lines("concat!(env! [\"CARGO_MANIFEST_DIR\"], a)"), [1]);
        assert_eq!(lines("option_env!(\"CARGO_MANIFEST_DIR\")"), [1]);
        for text in [
            "std::env::var(\"CARGO_MANIFEST_DIR\")",
            "env!(\"CARGO_TARGET_TMPDIR\")",
            "// env!(\"CARGO_MANIFEST_DIR\")",
        ] {
            assert!(lines(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn an_exception_covers_one_place() {
        let list = "# A comment\n\na.rs allow # b\na.rs sleep f # b\na.rs sleep f # c\n";
        let mut all = Exceptions::parse(list).unwrap();
        let file = Path::new("a.rs");
        assert!(all.take(file, "sleep f") && all.take(file, "sleep f"));
        assert!(!all.take(file, "sleep f"));
        assert!(!all.take(file, "sleep g") && !all.take(Path::new("b.rs"), "allow"));
        assert_eq!(all.unused(), (vec![], vec!["a.rs allow".into()]));
        let unused = Exceptions::parse(list).unwrap().unused();
        assert_eq!(unused.0, ["a.rs sleep f"]);
        assert!(Exceptions::parse("a.rs allow").is_err());
    }

    #[test]
    fn finds_a_mutation_that_a_killed_run_left() {
        let text = format!("fn f() -> u8 {{\n    0 {}\n}}\n", mutants::MARK);
        assert_eq!(mutation(&text), Some(2));
        assert_eq!(mutation("fn f() -> u8 {\n    0\n}\n"), None);
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        assert!(in_source("static mut X: u8 = 0; \"").is_err());
    }

    #[test]
    fn bans_a_family_of_crates() {
        assert_eq!(banned("wgpu-core"), Some("wgpu"));
        assert_eq!(banned("wasmtime"), Some("wasmtime"));
        assert_eq!(banned("operand"), None);
        assert_eq!(banned("randomize"), None);
    }
}
