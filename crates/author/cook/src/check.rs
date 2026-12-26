//! The checks that need no compiler.

use std::{
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::{TokenStream, TokenTree};
use serde_json::Value;

use crate::Error;

/// What cook needs to know about a script crate.
#[derive(Debug, PartialEq, Eq)]
pub struct Package {
    /// The name of the library, as in its file name.
    pub library: String,
    /// The folder of the library's source.
    pub source: PathBuf,
}

/// Reads the package of `manifest` from `cargo metadata`. A script crate is a library, depends on
/// `kepler-sdk` only and has no build script: its dependencies could break any rule unseen.
pub fn package(metadata: &str, manifest: &Path) -> Result<Package, String> {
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
    for dependency in package["dependencies"].as_array().into_iter().flatten() {
        let other = dependency["name"].as_str().unwrap_or_default();
        if dependency["kind"].as_str() != Some("dev") && other != "kepler-sdk" {
            return Err(format!(
                "{name} depends on {other}. A script crate depends on kepler-sdk only"
            ));
        }
    }
    let mut library = None;
    for target in package["targets"].as_array().into_iter().flatten() {
        let kinds: Vec<&str> = target["kind"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        if kinds.contains(&"custom-build") {
            return Err(format!("{name} has a build script"));
        }
        if kinds.contains(&"proc-macro") {
            return Err(format!("{name} is a procedural macro"));
        }
        if kinds.iter().any(|k| ["lib", "rlib", "cdylib"].contains(k)) {
            library = Some(target);
        }
    }
    let library = library.ok_or_else(|| format!("{name} has no library"))?;
    let source = Path::new(library["src_path"].as_str().unwrap_or_default());
    Ok(Package {
        library: library["name"]
            .as_str()
            .unwrap_or_default()
            .replace('-', "_"),
        source: source.parent().unwrap_or(source).to_owned(),
    })
}

/// `b` is canonical. Cargo may give a path through a link.
fn same(a: &Path, b: &Path) -> bool {
    a == b || fs::canonicalize(a).is_ok_and(|a| a == b)
}

/// Refuses a `static` in any Rust file under `folder`. Wasm undoes a change to one after a call,
/// but native code keeps it, and a snapshot misses it in both.
pub fn statics(folder: &Path) -> Result<(), Error> {
    let mut files = vec![];
    rust_files(folder, &mut files)?;
    files.sort();
    for file in files {
        let text = fs::read_to_string(&file)?;
        let tokens: TokenStream = text
            .parse()
            .map_err(|e| Error::Build(format!("{}: not Rust: {e}", file.display())))?;
        if let Some(line) = first_static(tokens) {
            return Err(Error::Static { file, line });
        }
    }
    Ok(())
}

fn rust_files(folder: &Path, files: &mut Vec<PathBuf>) -> Result<(), Error> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            rust_files(&path, files)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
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

    fn metadata(dependencies: &str, targets: &str) -> String {
        format!(
            r#"{{"packages": [{{
                "name": "kepler-example",
                "manifest_path": "/game/Cargo.toml",
                "dependencies": [{dependencies}],
                "targets": [{targets}]
            }}]}}"#
        )
    }

    const LIBRARY: &str =
        r#"{"name": "kepler_example", "kind": ["lib"], "src_path": "/game/src/lib.rs"}"#;
    const SDK: &str = r#"{"name": "kepler-sdk", "kind": null}"#;

    #[test]
    fn reads_a_script_crate() {
        let dev = r#"{"name": "wat", "kind": "dev"}"#;
        let found = package(
            &metadata(&[SDK, dev].join(","), LIBRARY),
            "/game/Cargo.toml".as_ref(),
        );
        let want = Package {
            library: "kepler_example".into(),
            source: "/game/src".into(),
        };
        assert_eq!(found, Ok(want));
    }

    #[test]
    fn refuses_what_is_not_a_script_crate() {
        let refused = |dependencies: &[&str], targets: &[&str]| {
            let text = metadata(&dependencies.join(","), &targets.join(","));
            package(&text, "/game/Cargo.toml".as_ref()).unwrap_err()
        };
        let serde = r#"{"name": "serde", "kind": null}"#;
        let tool = r#"{"name": "cc", "kind": "build"}"#;
        let build = r#"{"name": "build-script-build", "kind": ["custom-build"], "src_path": "/game/build.rs"}"#;
        let binary = r#"{"name": "game", "kind": ["bin"], "src_path": "/game/src/main.rs"}"#;
        assert!(refused(&[SDK, serde], &[LIBRARY]).contains("depends on serde"));
        assert!(refused(&[SDK, tool], &[LIBRARY]).contains("depends on cc"));
        assert!(refused(&[SDK], &[LIBRARY, build]).contains("build script"));
        assert!(refused(&[SDK], &[binary]).contains("no library"));
        let elsewhere = package(&metadata(SDK, LIBRARY), "/other/Cargo.toml".as_ref());
        assert!(elsewhere.unwrap_err().contains("no package"));
    }
}
