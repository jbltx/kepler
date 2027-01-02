//! What `check` says about texts that aren't in the corpus: broken ones, hostile ones, and rules
//! that no schema can say.

use kepler_content::{
    Document, Format, Kind, MAX_DEPTH, MAX_KEY, MAX_PROBLEMS, MAX_TEXT, Problem, Report, Value,
    check, check_as, check_folder, load,
};
use std::fs;
use std::path::PathBuf;

fn yaml(text: &str) -> Report {
    check("a.yaml", text, Format::Yaml)
}

fn json(text: &str) -> Report {
    check("a.json", text, Format::Json)
}

/// Each problem as its rule and path.
fn found(problems: &[Problem]) -> Vec<(&str, &str)> {
    problems.iter().map(|p| (p.rule, p.path.as_str())).collect()
}

fn long_form(report: &Report) -> serde_json::Value {
    assert_eq!(report.problems, []);
    serde_json::to_value(&report.documents[0].value).unwrap()
}

#[test]
fn a_report_lists_everything_that_is_wrong() {
    let report = yaml(
        "kind: Effect
name: GE_Burn
durationPolicy: Forever
durration: 5
modifiers:
  - {attribute: Health, operation: Add, magnitude: fast}
  - {attribute: Health, operation: Add}
grantedTags: [State.Burning, burning]
",
    );
    assert_eq!(
        found(&report.problems),
        [
            ("enum", "/durationPolicy"),
            ("additionalProperties", ""),
            ("type", "/modifiers/0/magnitude"),
            ("required", "/modifiers/1"),
            ("pattern", "/grantedTags/1"),
        ]
    );
    assert_eq!(report.documents, []);
    assert_eq!(
        report.problems[0].to_string(),
        r#"a.yaml#/durationPolicy: "Forever" isn't one of "Instant", "HasDuration", "Infinite""#
    );
}

#[test]
fn a_problem_says_why_a_rule_applies() {
    let report = yaml("kind: Effect\nname: A\ndurationPolicy: HasDuration\n");
    let message = "`duration` is missing, when `durationPolicy` is \"HasDuration\"";
    assert_eq!(report.problems[0].message, message);

    // A magnitude without a type isn't told what each type would need.
    let modifier = "{attribute: Health, operation: Add, magnitude: {value: 1}}";
    let report = yaml(&format!("kind: Effect\nname: A\nmodifiers: [{modifier}]\n"));
    assert_eq!(
        found(&report.problems),
        [("required", "/modifiers/0/magnitude")]
    );
}

#[test]
fn a_file_can_hold_several_documents() {
    let report = yaml(
        "# Only a comment.\n---\nkind: Curve\nname: A\npoints: [{in: 1, out: 1}]\n---\nkind: Curve\nname: B\n",
    );
    assert_eq!(report.documents.len(), 1);
    assert_eq!(report.problems.len(), 1);
    assert_eq!(report.problems[0].document, 1);
    let text = "a.yaml (document 2): `points` is missing";
    assert_eq!(report.problems[0].to_string(), text);
}

#[test]
fn a_written_null_is_a_document() {
    let curve = "kind: Curve\nname: A\npoints: [{in: 1, out: 1}]\n";
    for null in ["null", "~", "!!null", "!!null ''", "&a"] {
        let report = yaml(&format!("{curve}--- {null}\n---\n{curve}"));
        assert_eq!(found(&report.problems), [("type", "")], "{null}");
        assert_eq!(report.problems[0].document, 1, "{null}");
        assert_eq!(report.documents.len(), 2, "{null}");
    }
}

#[test]
fn an_empty_document_is_refused() {
    let curve = "kind: Curve\nname: A\npoints: [{in: 1, out: 1}]\n";
    // Nothing is written in these, and §1.3 refuses each: a document is a map.
    for empty in ["---\n", "--- # nothing\n", "---\n...\n"] {
        let report = yaml(&format!("{empty}{empty}---\n{curve}{empty}"));
        let places: Vec<usize> = report.problems.iter().map(|p| p.document).collect();
        assert_eq!(places, [0, 1, 3], "{empty:?}");
        assert!(
            report.problems.iter().all(|p| p.rule == "type"),
            "{empty:?}"
        );
        assert_eq!(report.documents.len(), 1, "{empty:?}");
    }
    // Such as the one a last `---` leaves.
    let report = yaml(&format!("{curve}---\n"));
    assert_eq!(found(&report.problems), [("type", "")]);
    assert_eq!(report.problems[0].document, 1);
    // A comment alone before the first `---` is no document.
    assert!(yaml(&format!("# A curve.\n---\n{curve}")).is_valid());
}

#[test]
fn a_tag_fits_only_what_is_written_as_its_type() {
    let read = |scalar: &str| {
        let text = format!("kind: Curve\nname: A\npoints: [{{in: {scalar}, out: 1}}]\n");
        yaml(&text)
    };
    for scalar in [
        "!!int 1",
        "!!int -12",
        "!!int +3",
        "!!int 0x1F",
        "!!int '1'",
        "!!float 1",
        "!!float 1.0",
        "!!float 1.0e+2",
    ] {
        assert!(read(scalar).is_valid(), "{scalar}");
    }
    for scalar in [
        "!!int 1.0",
        "!!int 1.",
        "!!int 1.0e+2",
        "!!int 1.5",
        "!!int '1.0'",
        "!!int true",
        "!!int",
        "!!int 010",
        "!!float 0x1F",
        "!!float .nan",
        "!!float .inf",
        "!!float text",
        "!!bool 1",
        "!!bool yes",
        "!!null 0",
        "!!null text",
        "!!timestamp 1",
        "!mine 1",
    ] {
        let report = read(scalar);
        let problem = ("portable", "/points/0/in");
        assert!(found(&report.problems).contains(&problem), "{scalar}");
        assert_eq!(report.documents, [], "{scalar}");
    }
}

#[test]
fn paths_are_those_that_the_author_wrote() {
    let report = yaml(
        "kind: AttributeSet
name: Vitals
attributes:
  Health: {default: full}
  Energy: {default: 5, colour: blue}
",
    );
    assert_eq!(
        found(&report.problems),
        [
            ("type", "/attributes/Health/default"),
            ("additionalProperties", "/attributes/Energy"),
        ]
    );
    assert_eq!(
        found(&report.notes),
        [
            ("spelling", "/attributes"),
            ("spelling", "/attributes/Health/default"),
            ("spelling", "/attributes/Energy/default"),
        ]
    );

    let report = yaml(
        "kind: Controller
name: Walker
attributeSets:
  - {set: Vitals, initial: {Health: full}}
",
    );
    assert_eq!(
        found(&report.problems),
        [("type", "/attributeSets/0/initial/Health")]
    );

    // `~` and `/` in a key have to be escaped in a JSON pointer.
    let report = json(
        r#"{"kind": "Scene", "name": "A", "placements": [
        {"controller": "Walker", "attributeOverrides": {"a/b~c": "x"}}]}"#,
    );
    let path = "/placements/0/attributeOverrides/a~1b~0c";
    assert_eq!(found(&report.problems), [("type", path)]);
}

#[test]
fn a_set_and_an_attribute_of_a_controller_have_a_name() {
    let report =
        yaml("kind: Controller\nname: Walker\nattributeSets: [{attributes: [{baseValue: 1}]}]\n");
    let missing = [
        ("required", "/attributeSets/0"),
        ("required", "/attributeSets/0/attributes/0"),
    ];
    assert_eq!(found(&report.problems), missing);
    let named = "attributeSets: [Vitals, {name: Stats, attributes: [{name: Speed, baseValue: 1}]}]";
    assert!(yaml(&format!("kind: Controller\nname: Walker\n{named}\n")).is_valid());
}

#[test]
fn keys_written_twice_are_refused() {
    let report = yaml("kind: Curve\nname: A\nname: B\npoints: [{in: 1, in: 2, out: 1}]\n");
    let twice = [("duplicate", "/name"), ("duplicate", "/points/0/in")];
    assert_eq!(found(&report.problems), twice);
    assert_eq!(report.documents, []);

    let report = json(
        r#"{"kind": "Curve", "name": "A", "n\u0061me": "B", "points": [{"in": 1, "in": 2, "out": 1}]}"#,
    );
    assert_eq!(found(&report.problems), twice);
    assert_eq!(report.documents, []);
}

#[test]
fn yaml_reads_the_same_in_both_versions_or_not_at_all() {
    let report = yaml(
        "kind: InputAction\nname: no\nvalueType: Digital\nconsumeInput: yes\ntapThreshold: 1e3\n",
    );
    let portable: Vec<&Problem> = (report.problems.iter())
        .filter(|p| p.rule == "portable")
        .collect();
    assert_eq!(portable.len(), 3);
    assert_eq!(portable[0].path, "/name");
    assert!(
        portable[0]
            .message
            .starts_with("`no` at line 2 column 7 is"),
        "{}",
        portable[0]
    );
    assert_eq!(portable[1].path, "/consumeInput");
    assert_eq!(portable[2].path, "/tapThreshold");
    assert_eq!(report.documents, []);

    // Quotes and a tag make it text. JSON has no such rule.
    let report = yaml("kind: Curve\nname: 'no'\npoints: [{in: 0x10, out: !!float 1}]\n");
    assert_eq!(
        long_form(&report),
        serde_json::json!({"kind": "Curve", "name": "no", "points": [{"in": 16, "out": 1}]})
    );
    assert!(yaml("kind: Curve\nname: !!str 010\npoints: [{in: 1, out: 1}]\n").is_valid());
    assert!(
        json(r#"{"kind": "Curve", "name": "no", "points": [{"in": 1e3, "out": 1}]}"#).is_valid()
    );
}

#[test]
fn yaml_that_json_cannot_say_is_refused() {
    for text in [
        "1: a",
        "~: a",
        "[a]: b",
        "{a: b}: c",
        "a: !mine b",
        "a: !!set {b}",
        "a: .nan",
    ] {
        let report = yaml(&format!("kind: Curve\nname: A\npoints: []\n{text}\n"));
        assert!(
            report.problems.iter().any(|p| p.rule == "portable"),
            "{text}: {report:?}"
        );
        assert_eq!(report.documents, []);
    }
}

#[test]
fn text_that_cannot_be_read() {
    for text in ["", "# nothing\n"] {
        assert_eq!(found(&yaml(text).problems), [("required", "")], "{text:?}");
    }
    let empty = [("type", ""), ("type", "")];
    assert_eq!(found(&yaml("---\n---\n").problems), empty);
    for text in ["a: [", "a: b: c", "\"", "a: *b", "a: &b [*b]", "%", "a: \0"] {
        assert_eq!(found(&yaml(text).problems), [("syntax", "")], "{text:?}");
    }
    for text in [
        "",
        "{",
        "{} {}",
        "{'a': 1}",
        "[1,]",
        "{\"a\": 1e999}",
        "\"\\ud800\"",
        "NaN",
    ] {
        assert_eq!(found(&json(text).problems), [("syntax", "")], "{text:?}");
    }
    for text in ["5", "text", "[a]", "null", "~", "--- !!null", "--- &a"] {
        assert_eq!(found(&yaml(text).problems), [("type", "")], "{text:?}");
    }
    let start =
        "\u{feff}{\"kind\": \"Curve\", \"name\": \"A\", \"points\": [{\"in\": 1, \"out\": 1}]}";
    assert!(json(start).is_valid() && yaml(start).is_valid());
}

#[test]
fn hostile_texts_are_refused_quickly() {
    let deep = |open: &str, close: &str, count| open.repeat(count) + "1" + &close.repeat(count);
    for count in [MAX_DEPTH + 1, 100_000] {
        for text in [deep("[", "]", count), deep("{\"a\":", "}", count)] {
            assert_eq!(found(&yaml(&text).problems), [("limit", "")]);
            assert_eq!(found(&json(&text).problems), [("limit", "")]);
        }
        let list = "- ".repeat(count);
        assert_eq!(found(&yaml(&list).problems), [("limit", "")]);
    }
    let fits = deep("[", "]", MAX_DEPTH);
    assert_eq!(found(&yaml(&fits).problems), [("type", "")]);
    assert_eq!(found(&json(&fits).problems), [("type", "")]);

    // Ten times as many values in each line, or a long text again and again.
    let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x, x]\n");
    for i in 1..20 {
        let again = format!("*a{}, ", i - 1).repeat(10);
        bomb += &format!("a{i}: &a{i} [{again}]\n");
    }
    assert_eq!(found(&yaml(&bomb).problems), [("limit", "")]);
    let long = format!(
        "a: &a {}\nb: [{}]\n",
        "x".repeat(1 << 20),
        "*a, ".repeat(10_000)
    );
    assert_eq!(found(&yaml(&long).problems), [("limit", "")]);
    // An alias can't hide depth either.
    let half = deep("[", "]", MAX_DEPTH / 2 + 1);
    let nested = half.replace('1', "*a");
    let text = format!("a: &a {half}\nb: {nested}\n");
    assert_eq!(found(&yaml(&text).problems), [("limit", "")]);

    // Many guessed spellings. Going through all of them for each one would take minutes.
    let mut text = String::from("kind: AttributeSet\nname: A\nattributes:\n");
    for i in 0..100_000 {
        text += &format!("  A{i}: {{default: 1}}\n");
    }
    let report = yaml(&text);
    assert!(report.is_valid() && report.more);

    let text = " ".repeat(MAX_TEXT + 1);
    assert_eq!(found(&yaml(&text).problems), [("limit", "")]);
    let text = format!("{{\"{}\": 1}}", "k".repeat(MAX_KEY + 1));
    assert_eq!(json(&text).problems[0].rule, "limit");
    assert_eq!(yaml(&text).problems[0].rule, "limit");
}

#[test]
fn aliases_repeat_what_their_anchor_holds() {
    let report = yaml("kind: Curve\nname: A\npoints: [&p {in: 1, out: 1}, {in: 2, out: 1}]\n");
    assert!(report.is_valid());
    let report =
        yaml("kind: Scene\nname: A\nplacements:\n  - &walker {controller: Walker}\n  - *walker\n");
    let walker = serde_json::json!({"controller": "Walker"});
    assert_eq!(
        long_form(&report)["placements"],
        serde_json::json!([walker, walker])
    );
    // An anchor ends with its document.
    let report = yaml("a: &a 1\n---\nb: *a\n");
    assert_eq!(report.problems.last().unwrap().rule, "syntax");
}

#[test]
fn the_number_of_problems_is_bounded() {
    let tags = "bad, ".repeat(MAX_PROBLEMS);
    let text = |tags: &str| format!("kind: Effect\nname: A\neffectTags: [{tags}]\n");
    let report = yaml(&text(&tags));
    assert_eq!((report.problems.len(), report.more), (MAX_PROBLEMS, false));
    let report = yaml(&text(&(tags + "bad")));
    assert_eq!((report.problems.len(), report.more), (MAX_PROBLEMS, true));
}

#[test]
fn unlisted_problems_still_refuse_their_document() {
    let curve =
        |name: &str| format!("---\nkind: Curve\nname: {name}\npoints: [{{in: 1, out: 1}}]\n");
    let bad = [
        // Found by the reader. Most of these fit the schema otherwise.
        curve("A\nname: B"),
        curve("!mine A"),
        curve("no"),
        curve("A\n1: x"),
        curve(&format!("A\n? {}\n: x", "k".repeat(MAX_KEY + 1))),
        curve("A\ndescription: !!seq {}"),
        // Found later: no map, no kind, a broken schema, and a rule that no schema can say.
        "--- null\n".into(),
        "---\nname: A\n".into(),
        curve("5"),
        curve("A").replace("}]", "}, {in: 1, out: 1}]"),
    ];
    let good = curve("Good");
    for (i, many) in bad.iter().enumerate() {
        for last in &bad {
            let text = many.repeat(MAX_PROBLEMS + 1) + &good + last + &good;
            for report in [
                yaml(&text),
                check_as(Kind::Curve, "a.yaml", &text, Format::Yaml),
            ] {
                let names = report.documents.iter().map(|document| {
                    let name = document.value.as_map().unwrap().get("name");
                    name.and_then(Value::as_text).unwrap()
                });
                assert_eq!(names.collect::<Vec<_>>(), ["Good", "Good"], "{i}, {last}");
                assert!(!report.is_valid() && report.more, "{i}, {last}");
                assert_eq!(report.problems.len(), MAX_PROBLEMS, "{i}, {last}");
            }
        }
    }

    // Notes have a limit too, and refuse nothing.
    let guess = good.replace("name:", "id:");
    let report = yaml(&(guess.repeat(MAX_PROBLEMS + 1) + &bad[0] + &guess));
    assert_eq!(report.documents.len(), MAX_PROBLEMS + 2);
    assert_eq!((report.problems.len(), report.more), (1, true));
}

#[test]
fn kinds_and_places() {
    let curve = |head: &str| format!("{head}\nname: A\npoints: [{{in: 1, out: 1}}]\n");
    let url = "$schema: https://ugas.jbltx.com/v1/schemas";
    let report = yaml(&curve(&format!("kind: Curve\n{url}/curve.json")));
    assert!(report.is_valid() && report.notes.is_empty());
    let report = yaml(&curve(&format!("kind: Curve\n{url}/scene.json")));
    assert!(report.is_valid());
    assert_eq!(found(&report.notes), [("mismatch", "/$schema")]);

    let read = |head: &str| check_as(Kind::Curve, "a.yaml", &curve(head), Format::Yaml);
    assert!(read("").is_valid());
    assert_eq!(read("").documents[0].kind, Kind::Curve);
    assert_eq!(found(&read("kind: Scene").problems), [("enum", "/kind")]);
    assert_eq!(found(&yaml(&curve("")).problems), [("required", "")]);
}

#[test]
fn rules_that_no_schema_can_say() {
    for (text, rule, path) in [
        (
            "kind: Effect\nname: A\nmodifiers: [{attribute: A.B.C, operation: Add, magnitude: 1}]",
            "reference",
            "/modifiers/0/attribute",
        ),
        (
            "kind: Effect\nname: A\nduration: {type: AttributeBased, backingAttribute: A.B.C}",
            "reference",
            "/duration/backingAttribute",
        ),
        (
            "kind: Scene\nname: A\nplacements: [{controller: A, attributeOverrides: {V.Health: 1, Health: 2}}]",
            "duplicate",
            "/placements/0/attributeOverrides/Health",
        ),
        (
            "kind: AttributeSet\nname: A\nattributes: [{name: H, defaultBaseValue: 1}, {name: H, defaultBaseValue: 1}]",
            "duplicate",
            "/attributes/1/name",
        ),
        (
            "kind: TagRegistry\ntags: [State.A, {tag: State.A}]",
            "duplicate",
            "/tags/1/tag",
        ),
        (
            "kind: Curve\nname: A\npoints: [{in: 1, out: 1}, {in: 1, out: 2}]",
            "order",
            "/points/1/in",
        ),
    ] {
        let report = yaml(text);
        assert_eq!(found(&report.problems), [(rule, path)], "{text}");
        assert_eq!(report.documents, []);
    }
    let points = "[{in: 0, out: 1}, {in: 1, out: 2}, {in: -0.0, out: 2}]";
    let report = yaml(&format!(
        "kind: InputModifier\nname: A\ntype: ResponseCurve\nparams: {{curvePoints: {points}}}"
    ));
    assert_eq!(
        found(&report.problems),
        [("duplicate", "/params/curvePoints/2/in")]
    );
}

/// Damages real documents in many ways. Whatever comes out, nothing may panic, and a valid document
/// has a long form that is valid too.
#[test]
fn damaged_documents_never_panic() {
    let root = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../gates/ugas/conformance/valid"
    );
    // A small generator, so that a failure happens again.
    let mut state = 1_u64;
    let mut random = |below: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        usize::try_from(state >> 40).unwrap() % below
    };
    let pieces = [
        "",
        " ",
        "\n",
        ":",
        "- ",
        "[",
        "]",
        "{",
        "}",
        "&a ",
        "*a",
        "'",
        "\"",
        "|",
        ">",
        "!",
        "%",
        "#",
        "?",
        "~",
        "010",
        "-1",
        "1e9",
        "null",
        "é",
        "\t",
        "\u{0}",
        "---\n",
        "name: x\n",
    ];
    let mut valid = 0;
    for entry in fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        let text = fs::read_to_string(&path).unwrap();
        let format = Format::of(path.to_str().unwrap()).unwrap();
        for _ in 0..100 {
            let mut chars: Vec<char> = text.chars().collect();
            for _ in 0..=random(3) {
                let start = random(chars.len());
                let end = chars.len().min(start + random(8));
                chars.splice(start..end, pieces[random(pieces.len())].chars());
            }
            let damaged: String = chars.into_iter().collect();
            let report = check("damaged", &damaged, format);
            assert!(
                !report.problems.is_empty() || !report.documents.is_empty(),
                "{damaged}"
            );
            for document in &report.documents {
                let long = serde_json::to_string(&document.value).unwrap();
                let again = check_as(document.kind, "again", &long, Format::Json);
                let same = |other: &Document| other.value == document.value;
                assert!(
                    again.documents.len() == 1 && same(&again.documents[0]),
                    "{damaged}\n{:?}",
                    again.problems
                );
                valid += 1;
            }
            let loaded = load(vec![report]);
            assert_eq!(loaded.game.is_some(), loaded.problems.is_empty());
        }
    }
    assert!(
        valid > 500,
        "{valid} valid documents are too few to say anything"
    );
}

/// A folder that goes away at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("b/c")).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_folder_is_read_in_order() {
    let folder = Folder::new("a_folder_is_read_in_order");
    let curve = "kind: Curve\nname: A\npoints: [{in: 1, out: 1}]\n";
    for name in ["b/z.yaml", "b/c/x.YML", "a.yaml", "c.yml"] {
        fs::write(folder.0.join(name), curve).unwrap();
    }
    fs::write(folder.0.join("d.json"), b"\xff").unwrap();
    fs::write(folder.0.join("readme.md"), "Not a document").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&folder.0, folder.0.join("b/loop")).unwrap();

    let reports = check_folder(&folder.0).unwrap();
    let valid: Vec<bool> = reports.iter().map(Report::is_valid).collect();
    assert_eq!(valid, [true, true, true, true, false]);
    assert_eq!(reports[4].problems[0].source, "d.json");
    assert_eq!(reports[4].problems[0].rule, "syntax");

    fs::write(folder.0.join("b/c/x.YML"), "kind: Curve").unwrap();
    let reports = check_folder(&folder.0).unwrap();
    assert_eq!(reports[1].problems[0].source, "b/c/x.YML");
    assert!(check_folder(&folder.0.join("missing")).is_err());
}

#[test]
fn values_keep_the_order_of_their_keys() {
    let report = yaml("name: A\npoints: [{out: 1, in: 1}]\nkind: Curve\n");
    let Value::Map(map) = &report.documents[0].value else {
        panic!("a document is a map")
    };
    let keys: Vec<&str> = map.iter().map(|(key, _)| key).collect();
    assert_eq!(keys, ["name", "points", "kind"]);
}
