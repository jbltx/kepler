//! The checks that need no compiler.

use std::{
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use serde_json::Value;

use crate::Error;

/// What cook needs to know about a script crate.
#[derive(Debug, PartialEq, Eq)]
pub struct Package {
    /// The name of the library, as in its file name.
    pub library: String,
    /// The folder of the library's source.
    pub source: PathBuf,
    /// The name, version and edition in its manifest.
    pub name: String,
    pub version: String,
    pub edition: String,
    /// The name it gives the SDK.
    pub sdk: String,
    /// Its folder and the root file of its library, as cargo names them.
    pub folder: PathBuf,
    pub file: PathBuf,
    /// The folders of the SDK and of the engine's crates that the SDK depends on, relative to the
    /// engine's.
    pub engine: Vec<PathBuf>,
    /// The folders of the other crates that the SDK depends on, as cargo names them.
    pub registry: Vec<PathBuf>,
    /// The workspace's folder. A `.d` file of a member names its files relative to it.
    pub root: PathBuf,
}

/// Reads the package of `manifest` from `cargo metadata`, with its dependencies resolved. A script
/// crate is a library, depends on the SDK of `sdk`, a canonical path, and on nothing else, and has
/// no features and no build script: its dependencies could break any rule unseen. Another crate named `kepler-sdk`
/// is not the SDK.
pub fn package(metadata: &str, manifest: &Path, sdk: &Path) -> Result<Package, String> {
    let metadata: Value = serde_json::from_str(metadata).map_err(|e| e.to_string())?;
    let packages = metadata["packages"].as_array().ok_or("no packages")?;
    let package = packages
        .iter()
        .find(|p| {
            p["manifest_path"]
                .as_str()
                .is_some_and(|p| same(Path::new(p), manifest))
        })
        .ok_or_else(|| format!("{} has no package", manifest.display()))?;
    let name = package["name"].as_str().unwrap_or_default();
    let nodes = metadata["resolve"]["nodes"]
        .as_array()
        .ok_or("no resolve")?;
    let by_id = |id: &str| packages.iter().find(|p| p["id"] == id);
    let linked = |id: &str| {
        nodes
            .iter()
            .filter(|n| n["id"] == id)
            .flat_map(|n| n["deps"].as_array().into_iter().flatten())
            .filter(|d| {
                d["dep_kinds"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|k| k["kind"].as_str() != Some("dev"))
            })
            .filter_map(|d| d["pkg"].as_str())
            .collect::<Vec<_>>()
    };
    let id = package["id"].as_str().unwrap_or_default();
    let mut todo = linked(id);
    if todo.is_empty() {
        // It could offer the entries itself, without the SDK's checks.
        return Err(format!("{name} doesn't depend on kepler-sdk"));
    }
    // On every platform, so in the wasm build and the native one. Without one, it could offer the
    // entries itself there.
    let everywhere = nodes
        .iter()
        .filter(|n| n["id"] == id)
        .flat_map(|n| n["deps"].as_array().into_iter().flatten())
        .filter(|d| {
            d["dep_kinds"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|k| k["kind"].is_null() && k["target"].is_null())
        })
        .filter_map(|d| d["pkg"].as_str())
        .filter_map(&by_id)
        .any(|p| p["name"] == "kepler-sdk");
    if !everywhere {
        return Err(format!(
            "{name} depends on kepler-sdk only on some platforms. A script crate depends on it on all"
        ));
    }
    for id in &todo {
        let other = by_id(id).ok_or_else(|| format!("{id} is not in the metadata"))?;
        let other_name = other["name"].as_str().unwrap_or_default();
        let path = Path::new(other["manifest_path"].as_str().unwrap_or_default());
        if other_name != "kepler-sdk" {
            return Err(format!(
                "{name} depends on {other_name}. A script crate depends on kepler-sdk only"
            ));
        }
        if !same(path, sdk) {
            return Err(format!(
                "{name} depends on the kepler-sdk of {}, not the engine's of {}",
                path.display(),
                sdk.display()
            ));
        }
    }
    let mut seen = vec![];
    while let Some(id) = todo.pop() {
        if !seen.contains(&id) {
            seen.push(id);
            todo.extend(linked(id));
        }
    }
    // The build has these and nothing else, whatever a `[patch]` says.
    let root = sdk.ancestors().nth(2).unwrap_or(sdk);
    let (mut engine, mut registry) = (vec![], vec![]);
    for id in seen {
        let other = by_id(id).ok_or_else(|| format!("{id} is not in the metadata"))?;
        let folder = folder(other);
        let source = other["source"].as_str();
        if source.is_some_and(|s| s.starts_with("registry+")) {
            registry.push(folder);
        } else if let (None, Ok(part)) = (source, canonical(&folder).strip_prefix(root)) {
            engine.push(part.to_owned());
        } else {
            return Err(format!(
                "kepler-sdk gets {} from {}, which is not the engine's. Remove the `[patch]`",
                other["name"].as_str().unwrap_or_default(),
                folder.display()
            ));
        }
    }
    engine.sort();
    registry.sort();
    for target in package["targets"].as_array().into_iter().flatten() {
        let kinds = kinds(target);
        if kinds.contains(&"custom-build") {
            return Err(format!("{name} has a build script"));
        }
        if kinds.contains(&"proc-macro") {
            return Err(format!("{name} is a procedural macro"));
        }
    }
    // Cook looks at one set of features, and a game could turn on another.
    if package["features"]
        .as_object()
        .is_some_and(|f| !f.is_empty())
    {
        return Err(format!("{name} has features"));
    }
    // `compiled` knows code by this name, and the root is the one file that no code names.
    let root_file = package["targets"].as_array().into_iter().flatten();
    for target in root_file.filter(|t| kinds(t).iter().any(|k| LIBRARIES.contains(k))) {
        let file = Path::new(target["src_path"].as_str().unwrap_or_default());
        if !is_rust(file) {
            return Err(format!("{} isn't named `.rs`", file.display()));
        }
    }
    let (library, file) = library(package)?;
    let sdk = package["dependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["name"] == "kepler-sdk" && d["kind"].is_null())
        .and_then(|d| d["rename"].as_str())
        .unwrap_or("kepler-sdk");
    let root = metadata["workspace_root"]
        .as_str()
        .ok_or("no workspace_root")?;
    Ok(Package {
        library,
        source: canonical(file.parent().unwrap_or(&file)),
        name: name.into(),
        version: package["version"].as_str().unwrap_or("0.0.0").into(),
        edition: package["edition"].as_str().unwrap_or("2015").into(),
        sdk: sdk.into(),
        folder: folder(package),
        file,
        engine,
        registry,
        root: canonical(Path::new(root)),
    })
}

/// The folder of a package, as cargo names it.
fn folder(package: &Value) -> PathBuf {
    let manifest = Path::new(package["manifest_path"].as_str().unwrap_or_default());
    manifest.parent().unwrap_or(manifest).to_owned()
}

/// What a pass of Clippy says about the library.
#[derive(Debug, PartialEq, Eq)]
pub struct Checked {
    /// Rustc's `.d` file.
    pub dep_info: PathBuf,
    /// From the release profile.
    pub opt_level: String,
    pub overflow_checks: bool,
}

/// The `.d` file and profile of the library of `manifest`, a canonical path, from the JSON messages of a
/// `cargo check` or `cargo clippy`. Rustc writes it next to the `.rmeta` file: `lib<name>.rmeta`
/// gives `<name>.d`.
///
/// Refuses a library with debug assertions, whichever profile or config turned them on: they would
/// hide code under `cfg(not(debug_assertions))`, which a game's release runs.
pub fn checked(messages: &str, manifest: &Path) -> Result<Checked, Error> {
    let artifact = messages
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|m| m["reason"] == "compiler-artifact")
        .filter(|m| {
            m["manifest_path"]
                .as_str()
                .is_some_and(|p| same(Path::new(p), manifest))
        })
        .find(|m| kinds(&m["target"]).iter().any(|k| LIBRARIES.contains(k)))
        .ok_or_else(|| Error::Io(format!("clippy gave no library for {}", manifest.display())))?;
    if artifact["profile"]["debug_assertions"] != false {
        return Err(Error::NotAScript(
            "its release profile has debug assertions. Remove `debug-assertions` from the profile"
                .into(),
        ));
    }
    let dep_info = artifact["filenames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| f.as_str().map(PathBuf::from))
        .find(|f| f.extension().is_some_and(|e| e == "rmeta"))
        .and_then(|rmeta| {
            let stem = rmeta.file_stem()?.to_str()?;
            let name = stem.strip_prefix("lib").unwrap_or(stem);
            Some(rmeta.with_file_name(format!("{name}.d")))
        })
        .ok_or_else(|| Error::Io(format!("clippy gave no .rmeta for {}", manifest.display())))?;
    let profile = &artifact["profile"];
    Ok(Checked {
        dep_info,
        opt_level: profile["opt_level"].as_str().unwrap_or("3").into(),
        overflow_checks: profile["overflow_checks"] == true,
    })
}

fn kinds(target: &Value) -> Vec<&str> {
    target["kind"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect()
}

/// The kinds of a library target. A script crate is refused earlier if it is a `proc-macro`.
const LIBRARIES: [&str; 6] = ["lib", "rlib", "cdylib", "dylib", "staticlib", "proc-macro"];

/// The name of the library of `package` and its root file, as cargo names it.
fn library(package: &Value) -> Result<(String, PathBuf), String> {
    let name = package["name"].as_str().unwrap_or_default();
    let target = package["targets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| kinds(t).iter().any(|k| LIBRARIES.contains(k)))
        .ok_or_else(|| format!("{name} has no library"))?;
    let file = target["src_path"].as_str().unwrap_or_default();
    let library = target["name"]
        .as_str()
        .unwrap_or_default()
        .replace('-', "_");
    Ok((library, file.into()))
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_owned())
}

/// `b` is canonical. Cargo may give a path through a link.
fn same(a: &Path, b: &Path) -> bool {
    a == b || fs::canonicalize(a).is_ok_and(|a| a == b)
}

/// Refuses a `static` in any Rust file under `folder`. Wasm undoes a change to one after a call,
/// but native code keeps it, and a snapshot misses it in both.
///
/// Also refuses the word `clippy` anywhere, as `cfg(clippy)` would show Clippy other code than the
/// one a game builds. The word is enough: without a procedural macro, no `cfg` can name `clippy`
/// unless the word is in a file. And a file that only a build without `cfg(clippy)` reads is
/// reached through a `cfg` that names it, in a file that Clippy read or under `folder`.
///
/// And refuses the words in [`MACHINE`].
///
/// It doesn't follow links, which can go round or lead anywhere. [`compiled`] looks at what rustc
/// really read, also behind a link.
pub fn statics(folder: &Path) -> Result<(), Error> {
    let mut files = vec![];
    rust_files(folder, &mut files)?;
    files.sort();
    for file in files {
        let tokens = tokens(&file)?;
        scan(file, tokens)?;
    }
    Ok(())
}

fn is_rust(file: &Path) -> bool {
    file.extension().is_some_and(|e| e == "rs")
}

fn tokens(file: &Path) -> Result<TokenStream, Error> {
    let not_rust =
        |e: &dyn std::fmt::Display| Error::Build(format!("{}: not Rust: {e}", file.display()));
    String::from_utf8(fs::read(file)?)
        .map_err(|e| not_rust(&e))?
        .parse()
        .map_err(|e| not_rust(&e))
}

/// The words without which no code can bring in a file that isn't named `.rs`: `include!` and
/// `#[path]`. A macro can only build them from a word that is in a file.
const INCLUDE: [&str; 2] = ["include", "r#include"];
const PATH: [&str; 2] = ["path", "r#path"];

/// Refuses a library whose root file doesn't start with `#![no_std]`, perhaps after other `#![...]`.
/// With it, the compiler refuses `std` in every build, also in one that cook never sees. Without a
/// `cfg_attr`, which could leave it out of some builds. [`MACHINE`] has the word that would bring
/// `std` back, `extern`.
pub fn no_std(root: &Path) -> Result<(), Error> {
    let mut tokens = tokens(root)?.into_iter();
    // Rustc skips a first line such as `#!/a #![no_std]`, so nothing but attributes can come before.
    loop {
        let next = [tokens.next(), tokens.next(), tokens.next()];
        let [
            Some(TokenTree::Punct(hash)),
            Some(TokenTree::Punct(bang)),
            Some(TokenTree::Group(attribute)),
        ] = next
        else {
            break;
        };
        if hash.as_char() != '#'
            || bang.as_char() != '!'
            || attribute.delimiter() != Delimiter::Bracket
        {
            break;
        }
        if attribute.stream().to_string() == "no_std" {
            return Ok(());
        }
    }
    Err(Error::Std { file: root.into() })
}

/// The words that let the machine, its folders or its environment into a script's code: `env!` and
/// `option_env!`, `extern crate std`, `extern` blocks, whose functions can ask the system anything,
/// and assembly, which can embed any file unseen. A macro or a `use` can rename them, so the word is enough.
const MACHINE: [&str; 12] = [
    "env",
    "r#env",
    "option_env",
    "r#option_env",
    "extern",
    "r#extern",
    "asm",
    "r#asm",
    "global_asm",
    "r#global_asm",
    "naked_asm",
    "r#naked_asm",
];

/// The methods of a pointer that give its address, or a number that depends on it, such as
/// `ptr.addr()`. In native code, an address differs in each run. The same goes for a cast of a
/// pointer to a number, which Clippy finds: see `ADDRESSES` in `lib.rs`. No path in `clippy.toml`
/// can name a method of a pointer, so the word is enough here too.
const ADDRESS: [&str; 12] = [
    "addr",
    "r#addr",
    "expose_provenance",
    "r#expose_provenance",
    "map_addr",
    "r#map_addr",
    "align_offset",
    "r#align_offset",
    "is_aligned",
    "r#is_aligned",
    "is_aligned_to",
    "r#is_aligned_to",
];

/// Refuses a `static` or `clippy` in any code that rustc read to build the library, from `dep_info`,
/// its `.d` file, and any file outside the script's folder. `#[path]`, `include!` and links can
/// bring in code from outside the library's source. Cargo's own `.d` file also lists the files of
/// `dependencies`, which are left out. A relative path is relative to the script's workspace.
///
/// The `.d` file also lists the data of `include_str!` and `include_bytes!`. A file named `.rs` is
/// always code here. Another one is data if the code has no word that could bring it in as code. If
/// it has one, the file must pass as both.
pub fn compiled(dep_info: &Path, package: &Package, dependencies: &[&Path]) -> Result<(), Error> {
    let text = fs::read_to_string(dep_info)?;
    let folder = canonical(&package.folder);
    let mut others = vec![];
    let (mut includes, mut paths) = (false, false);
    for listed in sources(&text) {
        // Clippy adds the manifest of the folder it runs in, the workspace's, which may name
        // `clippy` in its `[lints]`. A module only has this path if the library is at the
        // workspace's root, and then it is scanned.
        if listed == Path::new("Cargo.toml") && package.source != package.root {
            continue;
        }
        let file = canonical(&package.root.join(&listed));
        if dependencies.iter().any(|d| file.starts_with(d)) {
            continue;
        }
        // Clippy lists its own config, which is no Rust.
        if !is_rust(&listed) && fs::read(&file)? == crate::RULES.as_bytes() {
            continue;
        }
        // Another machine has other files there. A full path must also begin as the folder does, or
        // the build can't hide it.
        if !file.starts_with(&folder)
            || listed.is_absolute() && !listed.starts_with(&package.folder)
        {
            return Err(Error::Outside { file });
        }
        // The name that the code uses, and not the one behind a link.
        if !is_rust(&listed) {
            others.push(file);
            continue;
        }
        let tokens = tokens(&file)?;
        includes |= first_word(tokens.clone(), &INCLUDE).is_some();
        paths |= first_word(tokens.clone(), &PATH).is_some();
        scan(file, tokens)?;
    }
    if includes || paths {
        for file in others {
            // Rustc refuses to compile what isn't UTF-8.
            let Ok(text) = String::from_utf8(fs::read(&file)?) else {
                continue;
            };
            let Ok(tokens) = text.parse::<TokenStream>() else {
                return Err(Error::Unclear { file });
            };
            if scan(file.clone(), tokens).is_err() {
                return Err(Error::Unclear { file });
            }
        }
    }
    Ok(())
}

/// Refuses a `static`, the word `clippy` and those of [`MACHINE`] and [`ADDRESS`] in one file of the
/// script.
fn scan(file: PathBuf, tokens: TokenStream) -> Result<(), Error> {
    if let Some(line) = first_word(tokens.clone(), &["clippy", "r#clippy"]) {
        return Err(Error::Clippy { file, line });
    }
    if let Some(line) = first_word(tokens.clone(), &MACHINE) {
        return Err(Error::Machine { file, line });
    }
    if let Some(line) = first_word(tokens.clone(), &ADDRESS) {
        return Err(Error::Address { file, line });
    }
    if let Some(line) = first_static(tokens) {
        return Err(Error::Static { file, line });
    }
    Ok(())
}

/// The files of a `.d` file: `target: file file`, with a space in a name written `\ `.
fn sources(dep_info: &str) -> Vec<PathBuf> {
    let mut files = vec![];
    for line in dep_info.lines().filter(|l| !l.starts_with('#')) {
        let Some((_, list)) = line.split_once(": ") else {
            continue;
        };
        let mut file = String::new();
        let mut chars = list.chars().peekable();
        while let Some(c) = chars.next() {
            match c {
                '\\' if chars.peek() == Some(&' ') => file.push(chars.next().unwrap_or(' ')),
                ' ' if !file.is_empty() => files.push(PathBuf::from(std::mem::take(&mut file))),
                ' ' => {}
                c => file.push(c),
            }
        }
        if !file.is_empty() {
            files.push(PathBuf::from(file));
        }
    }
    files
}

fn rust_files(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let (path, kind) = (entry.path(), entry.file_type()?);
        if kind.is_dir() {
            rust_files(&path, files)?;
        } else if kind.is_file() && is_rust(&path) {
            files.push(path);
        }
    }
    Ok(())
}

/// The line of the first `static`. It reads tokens, not Rust, so it also sees one in a macro, such
/// as `thread_local!`. Comments and strings are not tokens, and `'static` is a lifetime.
fn first_static(tokens: TokenStream) -> Option<usize> {
    let mut before = None;
    for token in tokens {
        let found = match &token {
            TokenTree::Group(group) => first_static(group.stream()),
            TokenTree::Ident(word) if word == "static" && !is_quote(before.as_ref()) => {
                Some(word.span().start().line)
            }
            _ => None,
        };
        if found.is_some() {
            return found;
        }
        before = Some(token);
    }
    None
}

/// The line of the first identifier in `words`, also in a macro's input or `#[allow(clippy::x)]`:
/// a macro can take a word from either and put it in a `cfg`.
fn first_word(tokens: TokenStream, words: &[&str]) -> Option<usize> {
    tokens.into_iter().find_map(|token| match &token {
        TokenTree::Group(group) => first_word(group.stream(), words),
        TokenTree::Ident(word) if words.contains(&word.to_string().as_str()) => {
            Some(word.span().start().line)
        }
        _ => None,
    })
}

fn is_quote(token: Option<&TokenTree>) -> bool {
    matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == '\'')
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(source: &str) -> Option<usize> {
        first_static(source.parse().unwrap())
    }

    #[test]
    fn finds_statics() {
        assert_eq!(line("static X: u8 = 0;"), Some(1));
        assert_eq!(line("\npub static mut X: u8 = 0;"), Some(2));
        assert_eq!(line("fn f() { static X: u8 = 0; }"), Some(1));
        assert_eq!(line("thread_local! { static X: u8 = 0; }"), Some(1));
        assert_eq!(line("mod a { mod b { static X: u8 = 0; } }"), Some(1));
    }

    #[test]
    fn ignores_what_is_not_a_static() {
        assert_eq!(line("const X: &'static str = \"static\";"), None);
        assert_eq!(line("// static X: u8 = 0;\nfn f() {}"), None);
        assert_eq!(line("/* static */ fn r#static() {}"), None);
        assert_eq!(line("fn f<T: 'static>() {}"), None);
    }

    #[test]
    fn finds_the_word_clippy() {
        let line = |source: &str| first_word(source.parse().unwrap(), &["clippy", "r#clippy"]);
        assert_eq!(line("#[cfg(not(clippy))] fn f() {}"), Some(1));
        assert_eq!(
            line("\n#[cfg_attr(clippy, path = \"a.rs\")] mod a;"),
            Some(2)
        );
        assert_eq!(line("fn f() -> bool { cfg!(r#clippy) }"), Some(1));
        // A macro could put either in a `cfg`.
        assert_eq!(line("m!(clippy);"), Some(1));
        assert_eq!(line("#[allow(clippy::pedantic)] fn f() {}"), Some(1));
        assert_eq!(line("// clippy\nconst X: &str = \"clippy\";"), None);
        assert_eq!(line("fn f(clippy_free: u8) {}"), None);
    }

    const SDK: &str = "/engine/sdk/Cargo.toml";

    /// A crate at `/game` with `links` and `targets`. `links` are `(name, manifest, kind)`. The
    /// engine's SDK links `kepler-math`.
    fn metadata(links: &[(&str, &str, &str)], targets: &[serde_json::Value]) -> String {
        use serde_json::json;
        let lib = |path: &str| json!([{"name": "x", "kind": ["lib"], "src_path": path}]);
        let mut packages = vec![
            json!({"id": "game", "name": "kepler-example", "manifest_path": "/game/Cargo.toml",
                   "targets": targets}),
            json!({"id": "math", "name": "kepler-math", "manifest_path": "/engine/math/Cargo.toml",
                   "targets": lib("/engine/math/src/lib.rs")}),
        ];
        let mut deps = vec![];
        for (i, (name, manifest, kind)) in links.iter().enumerate() {
            let id = format!("link{i}");
            let source = manifest.replace("Cargo.toml", "src/lib.rs");
            packages.push(json!({"id": id, "name": name, "manifest_path": manifest,
                                 "targets": lib(&source)}));
            let kind = (!kind.is_empty()).then_some(*kind);
            deps.push(json!({"pkg": id, "dep_kinds": [{"kind": kind}]}));
        }
        let nodes = json!([
            {"id": "game", "deps": deps},
            {"id": "link0", "deps": [{"pkg": "math", "dep_kinds": [{"kind": null}]}]},
        ]);
        json!({"packages": packages, "resolve": {"nodes": nodes}, "workspace_root": "/game"})
            .to_string()
    }

    fn library() -> serde_json::Value {
        serde_json::json!({"name": "kepler_example", "kind": ["lib"], "src_path": "/game/src/lib.rs"})
    }

    const ENGINE: (&str, &str, &str) = ("kepler-sdk", SDK, "");

    #[test]
    fn reads_a_script_crate() {
        // A dev dependency isn't in the library.
        let dev = ("wat", "/elsewhere/wat/Cargo.toml", "dev");
        let found = package(
            &metadata(&[ENGINE, dev], &[library()]),
            "/game/Cargo.toml".as_ref(),
            SDK.as_ref(),
        );
        let want = Package {
            library: "kepler_example".into(),
            source: "/game/src".into(),
            name: "kepler-example".into(),
            version: "0.0.0".into(),
            edition: "2015".into(),
            sdk: "kepler-sdk".into(),
            folder: "/game".into(),
            file: "/game/src/lib.rs".into(),
            engine: vec!["math".into(), "sdk".into()],
            registry: vec![],
            root: "/game".into(),
        };
        assert_eq!(found, Ok(want));
    }

    #[test]
    fn refuses_what_is_not_a_script_crate() {
        let refused = |links: &[(&str, &str, &str)], targets: &[serde_json::Value]| {
            let text = metadata(links, targets);
            package(&text, "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err()
        };
        let lib = library();
        let serde = ("serde", "/registry/serde/Cargo.toml", "");
        let tool = ("cc", "/registry/cc/Cargo.toml", "build");
        let build = serde_json::json!(
            {"name": "build-script-build", "kind": ["custom-build"], "src_path": "/game/build.rs"});
        let binary =
            serde_json::json!({"name": "game", "kind": ["bin"], "src_path": "/game/src/main.rs"});
        assert!(refused(&[ENGINE, serde], std::slice::from_ref(&lib)).contains("depends on serde"));
        assert!(refused(&[ENGINE, tool], std::slice::from_ref(&lib)).contains("depends on cc"));
        assert!(refused(&[ENGINE], &[lib.clone(), build]).contains("build script"));
        assert!(refused(&[ENGINE], &[binary]).contains("no library"));
        let elsewhere = package(
            &metadata(&[ENGINE], &[lib]),
            "/other/Cargo.toml".as_ref(),
            SDK.as_ref(),
        );
        assert!(elsewhere.unwrap_err().contains("no package"));
    }

    #[test]
    fn refuses_a_crate_without_the_sdk() {
        let text = metadata(&[], &[library()]);
        let error = package(&text, "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err();
        assert!(error.contains("doesn't depend on kepler-sdk"), "{error}");
        // A dev dependency on it doesn't count.
        let text = metadata(&[("kepler-sdk", SDK, "dev")], &[library()]);
        let error = package(&text, "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err();
        assert!(error.contains("doesn't depend on kepler-sdk"), "{error}");
    }

    #[test]
    fn refuses_features_and_a_root_with_another_name() {
        let refused = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut text: serde_json::Value =
                serde_json::from_str(&metadata(&[ENGINE], &[library()])).unwrap();
            change(&mut text["packages"][0]);
            package(&text.to_string(), "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err()
        };
        let error = refused(&|p| p["features"] = serde_json::json!({"fast": []}));
        assert!(error.contains("has features"), "{error}");
        let error = refused(&|p| p["targets"][0]["src_path"] = "/game/src/lib.txt".into());
        assert!(error.contains("isn't named `.rs`"), "{error}");
    }

    /// Checks a script of these files, all of which rustc read.
    fn read(name: &str, files: &[(&str, &[u8])]) -> Result<(), Error> {
        let root = std::env::temp_dir().join(format!("kepler-cook-{}-{name}", std::process::id()));
        fs::create_dir_all(root.join("src")).unwrap();
        let mut list = String::from("x.wasm:");
        for (file, bytes) in files {
            fs::write(root.join(file), bytes).unwrap();
            list = format!("{list} {file}");
        }
        fs::write(root.join("x.d"), list).unwrap();
        let root = canonical(&root);
        let package = Package {
            library: "x".into(),
            source: root.join("src"),
            name: "x".into(),
            version: "0.0.0".into(),
            edition: "2024".into(),
            sdk: "kepler-sdk".into(),
            folder: root.clone(),
            file: root.join("src/lib.rs"),
            engine: vec![],
            registry: vec![],
            root: root.clone(),
        };
        let result = compiled(&root.join("x.d"), &package, &[]);
        fs::remove_dir_all(root).unwrap();
        result
    }

    #[test]
    fn embedded_data_is_not_code() {
        let embeds = b"const A: &str = include_str!(\"../a.txt\");";
        for data in ["static background", "clippy", "don't {"] {
            read(
                "data",
                &[("src/lib.rs", embeds), ("a.txt", data.as_bytes())],
            )
            .unwrap();
        }
    }

    #[test]
    fn refuses_what_could_be_code_or_data() {
        let data: (&str, &[u8]) = ("a.txt", b"static X: u8 = 0;");
        for code in [
            "include!(\"../a.txt\");",
            "#[path = \"../a.txt\"] mod a;",
            "use core::r#include as include_str; include_str!(\"../a.txt\");",
            // A macro that takes `include_str!` apart.
            "macro_rules! m { ($i:ident! ($p:literal)) => { #[path = $p] mod a; } } m!(include_str!(\"../a.txt\"));",
        ] {
            let error = read("unclear", &[("src/lib.rs", code.as_bytes()), data]).unwrap_err();
            assert!(matches!(error, Error::Unclear { .. }), "{code}: {error}");
        }
        let code: (&str, &[u8]) = ("src/lib.rs", b"include!(\"../a.txt\");");
        // Rustc skips a first line with `#!`, whatever it holds.
        let hidden = read("hidden", &[code, ("a.txt", b"#!/a \"\nstatic X: u8 = 0;")]);
        assert!(matches!(hidden, Err(Error::Unclear { .. })));
        let hidden = read("hidden-rs", &[("b.rs", b"#!/a \"\nstatic X: u8 = 0;")]);
        assert!(matches!(hidden, Err(Error::Build(_))));
        // Code without a `static`, and data that no compiler takes as code.
        read("clean", &[code, ("a.txt", b"const X: u8 = 0;")]).unwrap();
        read("rules", &[code, ("clippy.toml", crate::RULES.as_bytes())]).unwrap();
        read("bytes", &[code, ("a.png", b"\xff static")]).unwrap();
    }

    #[test]
    fn refuses_what_reads_the_machine() {
        for code in [
            "const X: &str = env!(\"CARGO_MANIFEST_DIR\");",
            "const X: Option<&str> = option_env!(\"X\");",
            "include!(concat!(env!(\"X\"), \".rs\"));",
            "use core::env as e; const X: &str = e!(\"X\");",
            "const X: &str = core::r#env!(\"X\");",
            "macro_rules! m { ($i:ident) => { $i!(\"X\") } } const X: &str = m!(env);",
            "extern crate std;",
            "#[cfg(not(target_arch = \"wasm32\"))] extern crate std as core2;",
            "macro_rules! m { ($i:item) => { $i } } m!(extern crate std;);",
            "unsafe extern \"C\" { fn getpid() -> i32; }",
            "core::arch::global_asm!(\".incbin \\\"/etc/hosts\\\"\");",
        ] {
            let error = read("machine", &[("src/lib.rs", code.as_bytes())]).unwrap_err();
            assert!(
                matches!(error, Error::Machine { line: 1, .. }),
                "{code}: {error}"
            );
        }
    }

    #[test]
    fn refuses_what_reads_an_address() {
        for code in [
            "fn f(x: u8) -> usize { (&raw const x).addr() }",
            "fn f(x: &u8) -> usize { core::ptr::from_ref(x).expose_provenance() }",
            "fn f(x: &u8) -> usize { core::ptr::from_ref(x).align_offset(8) }",
            "fn f(x: &u8) -> bool { core::ptr::from_ref(x).is_aligned_to(8) }",
            "fn f(x: &u8) { core::ptr::from_ref(x).map_addr(|a| a); }",
            "use core::primitive::usize as addr; fn f() {}",
            "macro_rules! m { ($p:expr, $i:ident) => { $p.$i() } } fn f(x: &u8) -> usize { m!(core::ptr::from_ref(x), addr) }",
        ] {
            let error = read("address", &[("src/lib.rs", code.as_bytes())]).unwrap_err();
            assert!(
                matches!(error, Error::Address { line: 1, .. }),
                "{code}: {error}"
            );
        }
        // Only the word: `addr_eq` compares two pointers and gives the same answer everywhere.
        read(
            "same-address",
            &[(
                "src/lib.rs",
                b"fn f(a: &u8, b: &u8) -> bool { core::ptr::addr_eq(a, b) } // addr",
            )],
        )
        .unwrap();
    }

    #[test]
    fn wants_no_std_in_every_build() {
        let check = |code: &str| {
            let file = std::env::temp_dir().join(format!("kepler-cook-{}.rs", std::process::id()));
            fs::write(&file, code).unwrap();
            let result = no_std(&file);
            fs::remove_file(file).unwrap();
            result
        };
        for code in [
            "#![no_std]",
            "//! A script.\n#![allow(dead_code)]\n// More.\n# ! [ no_std ]\nfn f() {}",
        ] {
            check(code).unwrap();
        }
        for code in [
            "",
            "fn f() {}",
            "// #![no_std]",
            "//! #![no_std]",
            "#![cfg_attr(not(test), no_std)]",
            "#![cfg_attr(target_arch = \"wasm32\", no_std)]",
            "#[no_std] mod a {}",
            "mod a { #![no_std] }",
            // Rustc skips this line.
            "#!/a #![no_std]\nfn f() {}",
        ] {
            let error = check(code).unwrap_err();
            assert!(matches!(error, Error::Std { .. }), "{code}: {error}");
        }
    }

    #[test]
    fn refuses_a_file_outside_the_folder() {
        let code: (&str, &[u8]) = ("src/lib.rs", b"");
        for (name, bytes) in [
            ("../kepler-cook-outside.txt", "x"),
            ("../kepler-cook-outside.rs", ""),
        ] {
            let error = read("outside", &[code, (name, bytes.as_bytes())]).unwrap_err();
            assert!(matches!(error, Error::Outside { .. }), "{name}: {error}");
        }
    }

    #[test]
    fn refuses_a_patched_dependency_of_the_sdk() {
        let refused = |source: Value| {
            let mut text: Value = serde_json::from_str(&metadata(&[ENGINE], &[library()])).unwrap();
            text["packages"][1]["manifest_path"] = "/patched/math/Cargo.toml".into();
            text["packages"][1]["source"] = source;
            package(&text.to_string(), "/game/Cargo.toml".as_ref(), SDK.as_ref())
        };
        assert!(
            refused(Value::Null)
                .unwrap_err()
                .contains("not the engine's")
        );
        assert!(
            refused("git+https://x/math".into())
                .unwrap_err()
                .contains("not the engine's")
        );
        let found = refused("registry+https://x/index".into()).unwrap();
        assert_eq!(found.registry, [PathBuf::from("/patched/math")]);
    }

    #[test]
    fn refuses_an_sdk_of_some_platforms_only() {
        let mut text: serde_json::Value =
            serde_json::from_str(&metadata(&[ENGINE], &[library()])).unwrap();
        text["resolve"]["nodes"][0]["deps"][0]["dep_kinds"][0]["target"] =
            "cfg(target_os = \"android\")".into();
        let error =
            package(&text.to_string(), "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err();
        assert!(error.contains("only on some platforms"), "{error}");
    }

    #[test]
    fn finds_the_dep_info_of_a_check() {
        let artifact = |manifest: &str, kind: &str, file: &str| {
            serde_json::json!({"reason": "compiler-artifact", "manifest_path": manifest,
                               "target": {"kind": [kind]}, "profile": {"debug_assertions": false, "opt_level": "s",
                               "overflow_checks": true},
                               "filenames": [file]})
            .to_string()
        };
        let messages = [
            artifact(
                "/engine/sdk/Cargo.toml",
                "lib",
                "/t/sdk/libkepler_sdk-1.rmeta",
            ),
            artifact("/game/Cargo.toml", "bin", "/t/game/libgame-2.rmeta"),
            artifact(
                "/game/Cargo.toml",
                "lib",
                "/t/game/libkepler_example-3.rmeta",
            ),
            r#"{"reason":"build-finished","success":true}"#.into(),
        ]
        .join("\n");
        assert_eq!(
            checked(&messages, "/game/Cargo.toml".as_ref()).unwrap(),
            Checked {
                dep_info: "/t/game/kepler_example-3.d".into(),
                opt_level: "s".into(),
                overflow_checks: true,
            }
        );
        assert!(checked(&messages, "/other/Cargo.toml".as_ref()).is_err());
        let debug = messages.replace("\"debug_assertions\":false", "\"debug_assertions\":true");
        let error = checked(&debug, "/game/Cargo.toml".as_ref()).unwrap_err();
        assert!(error.to_string().contains("debug assertions"), "{error}");
    }

    #[test]
    fn refuses_another_kepler_sdk() {
        let refused = |manifest: &str| {
            let text = metadata(&[("kepler-sdk", manifest, "")], &[library()]);
            package(&text, "/game/Cargo.toml".as_ref(), SDK.as_ref()).unwrap_err()
        };
        // A copy at a path, or from git, that could hold anything.
        assert!(refused("/game/fake-sdk/Cargo.toml").contains("not the engine's"));
        assert!(refused("/git/checkouts/kepler-sdk/Cargo.toml").contains("not the engine's"));
    }

    #[test]
    fn reads_a_dep_info_file() {
        let text = "/t/a.wasm: /g/src/lib.rs /g/my\\ dir/x.rs\n\n# env-dep:X\n";
        assert_eq!(
            sources(text),
            [
                PathBuf::from("/g/src/lib.rs"),
                PathBuf::from("/g/my dir/x.rs")
            ]
        );
    }
}
