//! `cargo xtask gltf-samples`: fetches the Khronos glTF sample models that
//! `crates/present/anim/samples.toml` lists, at its commit, into `target/gltf-samples/`, and checks
//! what `kepler-anim` reads from each. The models are never committed: CI keeps them in a cache.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Result, run, tools::hex_sha256};

const MANIFEST: &str = "crates/present/anim/samples.toml";
/// Only these, for each part of a model.
const LICENSES: [&str; 2] = ["CC0-1.0", "CC-BY-4.0"];
const GITHUB: &str = "https://github.com/";

#[derive(Debug, PartialEq)]
struct Manifest {
    /// Where each file comes from, with `/<model>/<path>` after it.
    base: String,
    models: Vec<Sample>,
}

#[derive(Debug, PartialEq)]
struct Sample {
    name: String,
    /// The model files that the test reads, each one variant.
    read: Vec<String>,
    /// Each file with its SHA-256.
    files: Vec<(String, String)>,
}

/// A path below the model's folder, without `..`.
fn below(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split(['/', '\\'])
            .all(|part| !part.is_empty() && part != "..")
}

fn parse(text: &str) -> Result<Manifest> {
    let toml: toml::Table = text.parse().map_err(|e| format!("{MANIFEST}: {e}"))?;
    let value = serde_json::to_value(toml).map_err(|e| e.to_string())?;
    let field = |v: &Value, name: &str| -> Result<String> {
        v[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("{MANIFEST}: no {name}"))
    };
    let repository = field(&value, "repository")?;
    let commit = field(&value, "commit")?;
    let repo = repository
        .strip_prefix(GITHUB)
        .ok_or_else(|| format!("{MANIFEST}: the repository isn't on GitHub"))?;
    if commit.len() != 40 || !commit.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{MANIFEST}: the commit isn't a full hash"));
    }
    let mut models = vec![];
    for model in value["model"].as_array().into_iter().flatten() {
        let name = field(model, "name")?;
        let bad = |why: &str| format!("{MANIFEST}: model {name}: {why}");
        if !below(&name) || name.contains('/') {
            return Err(bad("a name that isn't one folder"));
        }
        let credit = model["credit"].as_array().filter(|c| !c.is_empty());
        for part in credit.ok_or_else(|| bad("no credit"))? {
            let license = field(part, "license")?;
            if !LICENSES.contains(&license.as_str()) {
                return Err(bad(&format!("the license {license}")));
            }
            for name in ["what", "by", "owner", "year"] {
                field(part, name).map_err(|e| bad(&e))?;
            }
        }
        let strings = |name: &str| -> Option<Vec<String>> {
            model[name]
                .as_array()?
                .iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect()
        };
        let read = strings("read").ok_or_else(|| bad("no list read"))?;
        let mut files = vec![];
        for file in model["files"].as_array().ok_or_else(|| bad("no files"))? {
            let (Some(path), Some(sha)) = (file[0].as_str(), file[1].as_str()) else {
                return Err(bad("a file that isn't [path, sha256]"));
            };
            if !below(path) {
                return Err(bad(&format!("the path {path}")));
            }
            if sha.len() != 64 || !sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
                return Err(bad(&format!("{path}: not a SHA-256")));
            }
            files.push((path.to_owned(), sha.to_owned()));
        }
        if let Some(missing) = read.iter().find(|r| !files.iter().any(|(f, _)| f == *r)) {
            return Err(bad(&format!(
                "it reads {missing}, which isn't among its files"
            )));
        }
        models.push(Sample { name, read, files });
    }
    let mut names: Vec<_> = models.iter().map(|m| &m.name).collect();
    names.sort();
    if let Some(twice) = names.windows(2).find(|n| n[0] == n[1]) {
        return Err(format!("{MANIFEST}: model {} twice", twice[0]));
    }
    Ok(Manifest {
        base: format!("https://raw.githubusercontent.com/{repo}/{commit}/Models"),
        models,
    })
}

/// A path in a URL: each byte but letters, digits, `-._~` and `/` as `%XX`.
fn escaped(path: &str) -> String {
    path.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A value of a curl config file.
fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

fn has(path: &Path, sha: &str) -> bool {
    std::fs::read(path).is_ok_and(|b| hex_sha256(&b) == sha)
}

/// Fetches what isn't there or has another hash, then checks every file.
fn fetch(manifest: &Manifest, folder: &Path) -> Result {
    let mut config = String::new();
    let mut count = 0;
    for model in &manifest.models {
        for (path, sha) in &model.files {
            let file = folder.join(&model.name).join(path);
            if has(&file, sha) {
                continue;
            }
            let url = format!(
                "{}/{}/{}",
                manifest.base,
                escaped(&model.name),
                escaped(path)
            );
            config.push_str(&format!(
                "url = {}\noutput = {}\n",
                quoted(&url),
                quoted(&file.display().to_string())
            ));
            count += 1;
        }
    }
    if count > 0 {
        eprintln!("downloading {count} files of the glTF sample models");
        std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        let list = folder.join("curl.txt");
        std::fs::write(&list, config).map_err(|e| format!("{}: {e}", list.display()))?;
        let list = list.display().to_string();
        run::show(
            "curl",
            &[
                "-fsSL",
                "--retry",
                "3",
                "--parallel",
                "--parallel-max",
                "16",
                "--create-dirs",
                "--config",
                &list,
            ],
        )?;
    }
    verify(manifest, folder)
}

/// Removes a file with another hash, so that the next run fetches it again.
fn verify(manifest: &Manifest, folder: &Path) -> Result {
    for model in &manifest.models {
        for (path, sha) in &model.files {
            let file = folder.join(&model.name).join(path);
            if !has(&file, sha) {
                let _ = std::fs::remove_file(&file);
                return Err(format!("{}: not the SHA-256 {sha}", file.display()));
            }
        }
    }
    Ok(())
}

/// The model files that the test reads, one on each line, from the folder of the samples.
fn read_list(manifest: &Manifest) -> String {
    manifest
        .models
        .iter()
        .flat_map(|m| m.read.iter().map(move |r| format!("{}/{r}\n", m.name)))
        .collect()
}

fn folder(manifest: &Manifest) -> Result<PathBuf> {
    let commit = manifest.base.rsplit('/').nth(1).ok_or("no commit")?;
    let folder = run::target()?.join("gltf-samples").join(commit);
    std::path::absolute(&folder).map_err(|e| e.to_string())
}

/// For the gate: fetches the models and checks that each reads as `tests/samples.txt` says.
pub fn check() -> Result {
    run(false)
}

/// With `write`, writes `tests/samples.txt` anew instead.
pub fn run(write: bool) -> Result {
    let manifest = parse(&run::read(MANIFEST)?)?;
    let folder = folder(&manifest)?;
    fetch(&manifest, &folder)?;
    let list = folder.join("read.txt");
    std::fs::write(&list, read_list(&manifest)).map_err(|e| format!("{}: {e}", list.display()))?;
    let mut test = run::command(
        "cargo",
        &[
            "test",
            "-p",
            "kepler-anim",
            "--test",
            "samples",
            "--locked",
            "--quiet",
            "--",
            "--ignored",
        ],
    );
    test.env("KEPLER_GLTF_SAMPLES", &folder);
    if write {
        test.env("KEPLER_GLTF_SAMPLES_WRITE", "1");
    }
    run::show_command(&mut test)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Also the rule of the owner: only models that are CC0 or CC-BY 4.0 in every part.
    #[test]
    fn the_manifest_of_the_repo_is_sound() {
        let text = include_str!("../../crates/present/anim/samples.toml");
        let manifest = parse(text).unwrap();
        assert!(manifest.models.len() > 100);
        assert!(
            manifest
                .base
                .starts_with("https://raw.githubusercontent.com/KhronosGroup/glTF-Sample-Assets/")
        );
        let list = read_list(&manifest);
        assert!(list.contains("Box/glTF/Box.gltf\n"), "{list}");
    }

    fn manifest(model: &str) -> String {
        let commit = "0123456789abcdef0123456789abcdef01234567";
        format!(
            "repository = \"https://github.com/a/b\"\ncommit = \"{commit}\"\n[[model]]\n{model}"
        )
    }

    const SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn model(name: &str, license: &str, path: &str) -> String {
        format!(
            "name = \"{name}\"\n\
             credit = [{{ what = \"all\", by = \"x\", owner = \"x\", year = \"2020\", license = \"{license}\" }}]\n\
             read = [\"glTF/a.gltf\"]\n\
             files = [[\"glTF/a.gltf\", \"{SHA}\"], [\"{path}\", \"{SHA}\"]]"
        )
    }

    #[test]
    fn a_manifest_is_read_and_checked() {
        let good = parse(&manifest(&model("A b", "CC0-1.0", "glTF/x y.bin"))).unwrap();
        assert_eq!(
            good,
            Manifest {
                base: "https://raw.githubusercontent.com/a/b/0123456789abcdef0123456789abcdef01234567/Models".into(),
                models: vec![Sample {
                    name: "A b".into(),
                    read: vec!["glTF/a.gltf".into()],
                    files: vec![
                        ("glTF/a.gltf".into(), SHA.into()),
                        ("glTF/x y.bin".into(), SHA.into())
                    ],
                }],
            }
        );
        assert_eq!(read_list(&good), "A b/glTF/a.gltf\n");
        let refused = |m: String| parse(&m).unwrap_err();
        assert!(refused(manifest(&model("A", "CC-BY-NC-4.0", "x"))).contains("CC-BY-NC-4.0"));
        assert!(refused(manifest(&model("A", "CC0-1.0", "../x"))).contains("the path ../x"));
        assert!(refused(manifest(&model("A", "CC0-1.0", "/x"))).contains("the path /x"));
        assert!(refused(manifest(&model("..", "CC0-1.0", "x"))).contains("one folder"));
        let twice = format!(
            "{}\n[[model]]\n{}",
            model("A", "CC0-1.0", "x"),
            model("A", "CC0-1.0", "y")
        );
        assert!(refused(manifest(&twice)).contains("model A twice"));
        let no_read =
            model("A", "CC0-1.0", "x").replace("read = [\"glTF/a.gltf\"]", "read = [\"b\"]");
        assert!(refused(manifest(&no_read)).contains("it reads b"));
        let short = model("A", "CC0-1.0", "x").replace(SHA, "abc");
        assert!(refused(manifest(&short)).contains("not a SHA-256"));
        let no_credit = model("A", "CC0-1.0", "x").replace(
            "credit = [{ what = \"all\", by = \"x\", owner = \"x\", year = \"2020\", license = \"CC0-1.0\" }]",
            "credit = []",
        );
        assert!(refused(manifest(&no_credit)).contains("no credit"));
        let elsewhere = manifest(&model("A", "CC0-1.0", "x")).replace("github.com", "example.com");
        assert!(refused(elsewhere).contains("isn't on GitHub"));
        let short_commit = manifest(&model("A", "CC0-1.0", "x")).replace("01234567\"", "\"");
        assert!(refused(short_commit).contains("full hash"));
    }

    #[test]
    fn urls_and_curl_values_are_escaped() {
        assert_eq!(escaped("Unicode❤/a b.png"), "Unicode%E2%9D%A4/a%20b.png");
        assert_eq!(escaped("A-z_0.~/x"), "A-z_0.~/x");
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
    }

    #[test]
    fn a_file_with_another_hash_is_refused_and_removed() {
        let folder =
            std::env::temp_dir().join(format!("kepler-gltf-samples-{}", std::process::id()));
        let manifest = Manifest {
            base: "unused".into(),
            models: vec![Sample {
                name: "M".into(),
                read: vec![],
                files: vec![("a.bin".into(), SHA.into())],
            }],
        };
        std::fs::create_dir_all(folder.join("M")).unwrap();
        // The SHA-256 of nothing: the file is there, so nothing is downloaded.
        std::fs::write(folder.join("M/a.bin"), b"").unwrap();
        assert_eq!(fetch(&manifest, &folder), Ok(()));
        let mut other = manifest;
        other.models[0].files[0].1 = "0".repeat(64);
        assert!(
            verify(&other, &folder)
                .unwrap_err()
                .contains("not the SHA-256 000")
        );
        assert!(!folder.join("M/a.bin").exists());
        let _ = std::fs::remove_dir_all(&folder);
    }
}
