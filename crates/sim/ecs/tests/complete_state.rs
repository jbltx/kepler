//! Some serde attributes hide a field from snapshots and hashes, or write what the reader doesn't
//! expect, and serde doesn't tell the encoder. So the sources are the only place to refuse them.

use std::path::Path;

/// The encoder sees `skip_serializing_if` in a struct, but not in a tuple struct or tuple variant.
/// `tag` and `untagged` save fine, but need a self-describing format to load.
const REFUSED: [&str; 6] = [
    "skip",
    "skip_serializing",
    "skip_deserializing",
    "skip_serializing_if",
    "tag",
    "untagged",
];

/// The refused words inside `serde(...)`, with their line.
fn refused(source: &str) -> Vec<(usize, String)> {
    // Comments may name the attribute. Blank lines keep the numbers right.
    let code: String = source
        .lines()
        .map(|l| l.split("//").next().unwrap_or_default().to_owned() + "\n")
        .collect();
    let is_word = |c: char| c.is_alphanumeric() || c == '_';
    let mut found = vec![];
    for (at, _) in code.match_indices("serde") {
        let arguments = code[at + 5..].trim_start();
        if code[..at].ends_with(is_word) || !arguments.starts_with('(') {
            continue;
        }
        let line = code[..at].matches('\n').count() + 1;
        let (mut depth, mut in_text, mut word) = (0, false, String::new());
        for c in arguments.chars() {
            if !in_text && is_word(c) {
                word.push(c);
                continue;
            }
            if REFUSED.contains(&word.as_str()) {
                found.push((line, word.clone()));
            }
            word.clear();
            match c {
                '"' => in_text = !in_text,
                '(' if !in_text => depth += 1,
                ')' if !in_text => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                break;
            }
        }
    }
    found
}

fn check(folder: &Path, errors: &mut Vec<String>) -> usize {
    let mut files = 0;
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files += check(&path, errors);
        } else if path.extension().is_some_and(|e| e == "rs") && !path.ends_with(file!()) {
            files += 1;
            for (line, word) in refused(&std::fs::read_to_string(&path).unwrap()) {
                errors.push(format!("{}:{line}: serde({word})", path.display()));
            }
        }
    }
    files
}

#[test]
fn no_state_misleads_the_encoder() {
    let sim = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut errors = vec![];
    assert!(check(sim, &mut errors) > 5, "the sources weren't found");
    assert!(
        errors.is_empty(),
        "a snapshot can't hold these types, see `kepler_ecs::codec`:\n{}",
        errors.join("\n")
    );
}

#[test]
fn every_refused_attribute_is_found() {
    for bad in [
        "#[serde(skip)]",
        "#[serde(default, skip)]",
        "#[serde(\n    default = \"a::b\",\n    skip,\n)]",
        "#[serde(skip_serializing)]",
        "#[serde(skip_deserializing)]",
        "#[cfg_attr(all(), serde(skip))]",
        "struct C(#[serde(skip_serializing_if = \"Option::is_none\")] Option<u8>, u8);",
        "#[serde(tag = \"kind\")]",
        "#[serde(untagged)]",
        "#[serde (rename(serialize = \")\"), skip)]",
    ] {
        assert_eq!(refused(&format!("\n{bad} a: u8,")).len(), 1, "{bad}");
    }
    assert_eq!(refused("\n#[serde(skip)]"), [(2, "skip".into())]);
    for good in [
        "// #[serde(skip)]",
        "#[serde(rename = \"skip\", rename_all = \"tag\")]",
        "#[serde(default)] skip: u8",
        "use serde::Serialize; fn skip() {}",
    ] {
        assert_eq!(refused(good), [], "{good}");
    }
}
