//! Runs the behavior corpus of UGAS, `gates/ugas/conformance/behavior`, for the models `prediction`
//! (§13.4, §13.5, §13.8), over `kepler_ugas::prediction`, and `async` (§8.8), over
//! `kepler_ugas::validation`.

mod adapter;
mod authority;
mod compare;
mod corpus;

use adapter::{Client, Failure};
use authority::Authority;
use compare::{problem, same};
use corpus::{MANIFEST, SCENARIOS};
use serde_json::{Value, json};

/// The models this runner adapts. The corpus has one more, `rng`.
const MODELS: &[&str] = &["prediction", "async"];

/// The scenarios this runtime fails, by what it lacks. If one of these passes, take it out.
const PENDING: &[&str] = &[
    // Requests of several nodes: a request has its root alone.
    "N1-blocked-at-prediction",
    "N3-child-failure",
    "N3-invalid-child-success",
    "N3-replay-ineligible-branch",
    "N6-cancel-wins",
    "N8-default-limits",
    "N8-invalid-group-shape",
    "N8-invalid-parent",
    "R4-streams-per-seed-and-sub",
    // A periodic effect with draws, or of a request of several nodes.
    "N3-numeric-representation",
    "R8-a-withheld-stream-is-not-drawn",
    "R8-holders-do-not-share-a-cursor",
    "R8-state-names-no-controller-stream",
    "R8-update-rebases-a-stream",
    // Overlays on another GC.
    "N1-retransmit-with-explicit-defaults",
    "N2-replay-unaffordable-root",
    "N5-reconnect-clears-identities",
    "N6-authoritative-only",
    "N6-cancel-ends-local-activation",
    "N6-cross-gc-overlay",
    "N6-overlay-retirement",
    "N6-overlays-in-numeric-order",
    // A missing replay suffix, and a new epoch.
    "N5-late-duplicate-and-reconnect",
    "N5-reconnect-keeps-owner",
    // A prediction that fails after it started, and is unwound.
    "N9-local-failure-receipt",
    "R4-late-nonpredictable",
    "R4-late-nonpredictable-keeps-other-speculation",
    // Draws of a node, and the rolls they leave.
    "R4-authority-fallback",
    "R4-invalid-seed-range",
    "R4-invalid-seed-text",
    "R4-replay-restores-stream",
];

fn is_adapted(json: &str) -> bool {
    let model = &serde_json::from_str::<Value>(json).unwrap()["model"];
    MODELS.iter().any(|m| model == m)
}

/// The runtime as a model of the corpus sees it.
enum Adapter {
    Client(Box<Client>),
    Authority(Box<Authority>),
}

impl Adapter {
    fn new(fixture: &Value) -> Result<Self, Failure> {
        match fixture["model"].as_str() {
            Some("async") => Ok(Self::Authority(Box::new(Authority::new(fixture)?))),
            _ => Ok(Self::Client(Box::new(Client::new(fixture)?))),
        }
    }

    fn step(&mut self, op: &str, args: &Value) -> Result<(), Failure> {
        match self {
            Self::Client(client) => client.step(op, args),
            Self::Authority(authority) => authority.step(op, args),
        }
    }

    fn observe(&self) -> Value {
        match self {
            Self::Client(client) => client.observe(),
            Self::Authority(authority) => authority.observe(),
        }
    }
}

/// What is wrong with a scenario: its first failing step. Empty if it passes.
fn problems(json: &str) -> Vec<String> {
    let fixture: Value = serde_json::from_str(json).unwrap();
    let mut client = match Adapter::new(&fixture) {
        Ok(client) => client,
        Err(why) => return vec![format!("initial: {why:?}")],
    };
    let steps = fixture["steps"].as_array().unwrap();
    for (n, step) in steps.iter().enumerate() {
        let n = n + 1;
        let result = client.step(step["op"].as_str().unwrap(), &step["args"]);
        let got = match result {
            Ok(()) => None,
            Err(Failure::Error(why)) => Some(why),
            Err(Failure::Unsupported(what)) => {
                return vec![format!("step {n}: this runtime can't do {what}")];
            }
        };
        let want = step.get("error").and_then(Value::as_str);
        if want != got.as_deref() {
            return vec![format!("step {n}: want error {want:?}, have {got:?}")];
        }
        if let Some(expect) = step.get("expect")
            && let Some(why) = problem(expect, &client.observe())
        {
            return vec![format!("step {n}: {why}")];
        }
    }
    vec![]
}

/// The file names that `scenarios.txt` lists, without `.json`.
fn manifest(text: &str) -> Vec<&str> {
    let lines = text.lines().map(str::trim);
    let lines = lines.filter(|l| !l.is_empty() && !l.starts_with('#'));
    lines
        .map(|l| l.strip_suffix(".json").unwrap_or(l))
        .collect()
}

/// Everything that makes the corpus fail.
fn verdict(scenarios: &[(&str, &str)], manifest: &[&str], pending: &[&str]) -> Vec<String> {
    let mut failures = vec![];
    let ids: Vec<&str> = scenarios.iter().map(|(id, _)| *id).collect();
    if ids != manifest {
        failures.push("`corpus.rs` and `scenarios.txt` list different scenarios".into());
    }
    for p in pending {
        let known = scenarios
            .iter()
            .any(|(id, json)| id == p && is_adapted(json));
        if !known {
            failures.push(format!(
                "{p} is pending, but there is no such scenario of {MODELS:?}"
            ));
        }
    }
    for (id, json) in scenarios {
        if serde_json::from_str::<Value>(json).unwrap()["id"] != **id {
            failures.push(format!("{id}: the file has another id"));
        }
        if !is_adapted(json) {
            continue;
        }
        let problems = problems(json);
        match (pending.contains(id), problems.is_empty()) {
            (true, true) => failures.push(format!("{id} passes: it is no longer pending")),
            (false, false) => failures.push(format!("{id}: {}", problems.join("\n  "))),
            _ => {}
        }
    }
    failures
}

#[test]
fn the_corpus_passes_except_what_is_pending() {
    let failures = verdict(SCENARIOS, &manifest(MANIFEST), PENDING);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    let all = SCENARIOS.iter().filter(|(_, json)| is_adapted(json));
    let all = all.count();
    println!(
        "{} of {all} scenarios of {MODELS:?} pass",
        all - PENDING.len()
    );
}

#[test]
fn the_verdict_notices_what_is_wrong_with_the_lists() {
    let (id, json) = *SCENARIOS
        .iter()
        .find(|(id, json)| is_adapted(json) && !PENDING.contains(id))
        .expect("a scenario passes");
    let one = &[(id, json)][..];
    assert_eq!(verdict(one, &[id], &[]), [""; 0]);
    let fails = |scenarios: &[(&str, &str)], manifest: &[&str], pending: &[&str], why: &str| {
        let failures = verdict(scenarios, manifest, pending);
        assert!(failures.iter().any(|f| f.contains(why)), "{failures:?}");
    };
    fails(one, &[id], &[id], "no longer pending");
    fails(one, &[id, "N0"], &[], "different scenarios");
    fails(one, &[id], &["N0"], "no such scenario");
    fails(&[("N0", json)], &["N0"], &[], "another id");
    let other = SCENARIOS.iter().find(|(_, json)| !is_adapted(json));
    let other = *other.expect("the corpus has other models");
    fails(&[other], &[other.0], &[other.0], "no such scenario");
    // An expectation of a field that no observation has.
    let broken = json.replacen("\"expect\": {", "\"expect\": {\"mood\": 1, ", 1);
    fails(&[(id, &broken)], &[id], &[], "mood is not observed");
}

#[test]
fn the_manifest_skips_comments_and_blank_lines() {
    assert_eq!(
        manifest("# a\n\nA1-x.json\n  B2-y.json \n"),
        ["A1-x", "B2-y"]
    );
}

#[test]
fn values_are_compared_as_the_corpus_says() {
    assert!(same(&json!(1), &json!(1.0)));
    assert!(same(&json!(10), &json!(1e1)));
    assert!(!same(&json!(1), &json!(2)));
    assert!(!same(&json!(1), &json!(true)));
    assert!(!same(&json!([1]), &json!([true])));
    assert!(same(
        &json!({"a": 1, "b": [2]}),
        &json!({"b": [2.0], "a": 1})
    ));
    assert!(!same(&json!({"a": 1}), &json!({"a": 1, "b": 2})));
    assert!(!same(&json!({"a": 1}), &json!({"b": 1})));
    assert!(!same(&json!([1, 2]), &json!([2, 1])));
    assert!(!same(&json!([1]), &json!([1, 1])));
    assert!(same(&json!("1:0"), &json!("1:0")));
    assert!(!same(&json!("1"), &json!(1)));
}

#[test]
fn only_the_elapsed_time_of_the_period_has_a_tolerance() {
    let period = |elapsed: f64, count: f64| json!({"state": {"period": {"elapsed": elapsed, "count": count}}});
    let want = json!({"state": {"period": {"elapsed": 5, "count": 2}}});
    assert_eq!(problem(&want, &period(5.000_000_000_000_001, 2.0)), None);
    assert_eq!(problem(&want, &period(5.000_000_001, 2.0)), None);
    assert!(problem(&want, &period(5.000_000_01, 2.0)).is_some());
    assert!(problem(&want, &period(5.0, 2.000_000_000_000_001)).is_some());
    let big = json!({"state": {"period": {"elapsed": 1e7, "count": 2}}});
    assert_eq!(problem(&big, &period(1e7 + 0.009, 2.0)), None);
    assert!(problem(&big, &period(1e7 + 0.011, 2.0)).is_some());
    // Elsewhere, numbers are exact.
    assert!(!same(
        &json!({"elapsed": 5}),
        &json!({"elapsed": 5.000_000_000_000_001})
    ));
    let mana = |mana: f64| json!({"state": {"mana": mana}});
    assert!(problem(&mana(5.0), &mana(5.000_000_000_000_001)).is_some());
}

#[test]
fn an_expectation_names_what_it_asserts() {
    let seen = json!({"ready": true, "journal": [1]});
    assert_eq!(problem(&json!({"ready": true}), &seen), None);
    assert!(problem(&json!({}), &seen).is_some());
    assert!(problem(&json!({"ready": false}), &seen).is_some());
    let missing = problem(&json!({"rolls": {}}), &seen).unwrap();
    assert!(missing.contains("not observed"), "{missing}");
}
