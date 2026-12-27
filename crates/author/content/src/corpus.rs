//! Tests with the documents of the specification in `gates/ugas`: the folders `normalization`,
//! `valid` and `invalid` of its conformance corpus, its examples, and its genre packs.

use crate::report::Problems;
use crate::schema::{self, Checker};
use crate::*;
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

fn folder(name: &str) -> PathBuf {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../gates/ugas");
    PathBuf::from(root).join(name)
}

/// A JSON file of the corpus that isn't a document itself. This keeps the order of keys.
fn json(file: &str) -> Value {
    let text = fs::read_to_string(folder(file)).unwrap();
    let mut problems = Problems::new(file);
    let mut trees = read::read(&text, Format::Json, &mut problems);
    assert_eq!(problems.list, []);
    trees.remove(0).1
}

/// The files of a folder of the corpus, without those that say what to expect.
fn files(name: &str) -> BTreeSet<String> {
    let entries = fs::read_dir(folder(name)).unwrap();
    let names = entries.map(|entry| entry.unwrap().file_name().into_string().unwrap());
    let other = [
        "README.md",
        "manifest.json",
        "format.schema.json",
        "expected.json",
    ];
    names
        .filter(|name| !other.contains(&name.as_str()))
        .collect()
}

/// What the schema says about a tree as it is.
fn schema_problems(kind: Kind, tree: &Value) -> Vec<Problem> {
    let mut problems = Problems::default();
    let root = schema::of(kind);
    let path = String::new();
    Checker {
        root,
        problems: &mut problems,
        path,
    }
    .check(root, tree);
    problems.list
}

fn text<'a>(map: &'a Map, key: &str) -> &'a str {
    map.get(key).and_then(Value::as_text).unwrap()
}

#[test]
fn normalization() {
    let manifest = json("conformance/normalization/manifest.json");
    let ids = manifest.as_map().unwrap().get("cases").unwrap();
    let ids: BTreeSet<String> = (ids.as_list().unwrap().iter())
        .map(|id| format!("{}.json", id.as_text().unwrap()))
        .collect();
    assert_eq!(ids, files("conformance/normalization"));
    assert_eq!(ids.len(), 80);

    for id in ids {
        let case = json(&format!("conformance/normalization/{id}"));
        let case = case.as_map().unwrap();
        let schema = text(case, "type");
        let kind = Kind::ALL
            .into_iter()
            .find(|kind| kind.schema_name() == schema);
        let kind = kind.unwrap();
        let input = case.get("input").unwrap();
        let read = |value| {
            let written = serde_json::to_string(value).unwrap();
            check_as(kind, &id, &written, Format::Json)
        };

        // Only a guessed spelling is refused by the schema and named in a note.
        let report = read(input);
        let tolerated = text(case, "tier") == "tolerated";
        assert_eq!(!schema_problems(kind, input).is_empty(), tolerated, "{id}");
        if case.has("refused") {
            assert!(!report.is_valid() && report.documents.is_empty(), "{id}");
            continue;
        }
        assert_eq!(report.problems, [], "{id}");
        assert_eq!(!report.notes.is_empty(), tolerated, "{id}");

        let expected = case.get("expected").unwrap();
        assert_eq!(report.documents[0].value, *expected, "{id}");
        let again = read(expected);
        assert_eq!(again.documents[0].value, *expected, "{id}, a second time");
        assert_eq!(again.notes, [], "{id}, a second time");
    }
}

#[test]
fn valid() {
    let reports = check_folder(&folder("conformance/valid")).unwrap();
    let names: BTreeSet<String> = files("conformance/valid");
    assert_eq!(reports.len(), names.len());
    assert_eq!(reports.len(), 49);
    for report in reports {
        assert_eq!(report.problems, []);
        assert!(!report.documents.is_empty());
    }
}

#[test]
fn invalid() {
    let expected = json("conformance/invalid/expected.json");
    let expected = expected.as_map().unwrap();
    let names: BTreeSet<String> = expected.iter().map(|(name, _)| name.into()).collect();
    assert_eq!(names, files("conformance/invalid"));
    assert_eq!(names.len(), 135);

    let mut wrong = Vec::new();
    for (name, why) in expected.iter() {
        let why = why.as_map().unwrap();
        let written = fs::read_to_string(folder("conformance/invalid").join(name)).unwrap();
        let format = Format::of(name).unwrap();
        let report = check(name, &written, format);

        // The corpus says what the schemas alone refuse, before any spelling is rewritten.
        let mut problems = Problems::new(name);
        let trees = read::read(&written, format, &mut problems);
        let mut notes = Problems::new(name);
        if let Some(kind) = kind::find(&trees[0].1, None, &mut problems, &mut notes) {
            problems.list.extend(schema_problems(kind, &trees[0].1));
        }
        let place = text(why, "path");
        let path = if place.is_empty() {
            String::new()
        } else {
            format!("/{place}")
        };
        let fits = |p: &Problem| p.rule == text(why, "keyword") && p.path == path;
        if !problems.list.iter().any(fits) {
            wrong.push(format!("{name}: {why:?}\n  {:?}", problems.list));
        }
        assert_eq!(report.is_valid(), why.has("tolerated"), "{name}");
        assert_eq!(report.is_valid(), !report.documents.is_empty(), "{name}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn examples_and_genres() {
    let mut documents = 0;
    for name in ["schemas/examples", "genres"] {
        for report in check_folder(&folder(name)).unwrap() {
            assert_eq!(report.problems, []);
            assert_eq!(report.notes, []);
            documents += report.documents.len();
            for document in report.documents {
                // The long form is valid, and its own long form.
                let written = serde_json::to_string(&document.value).unwrap();
                let again = check_as(document.kind, "again", &written, Format::Json);
                assert_eq!(again.problems, []);
                assert_eq!(again.documents.len(), 1);
                assert_eq!(again.documents[0].kind, document.kind);
                assert_eq!(again.documents[0].value, document.value);
            }
        }
    }
    println!("{documents} documents");
}
