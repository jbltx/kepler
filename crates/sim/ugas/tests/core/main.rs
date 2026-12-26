//! Runs the core corpus of UGAS, `gates/ugas/conformance/core`.

mod compare;
mod corpus;
mod run;
mod scenario;

use compare::problem;
use corpus::{MANIFEST, SCENARIOS};
use run::{Pace, run};
use serde_json::{Value, json};

/// What the runtime can't do yet: whole series, or single ids. If one of these passes, take it out.
const PENDING: &[&str] = &[
    "G", // genre packs
    "S", // save documents
];

fn is_pending(id: &str, pending: &[&str]) -> bool {
    pending
        .iter()
        .any(|p| *p == id || (p.len() == 1 && id.starts_with(p)))
}

/// What is wrong with a scenario. Empty if it passes.
fn problems(json: &str) -> Vec<String> {
    let expect = serde_json::from_str::<Value>(json).unwrap()["expect"].clone();
    match run(json, Pace::Ticks, false) {
        Err(why) => vec![why],
        Ok(run) => {
            let expect = expect.as_array().unwrap();
            assert_eq!(expect.len(), run.observed.len());
            let pairs = expect.iter().zip(&run.observed).enumerate();
            pairs
                .filter_map(|(n, (e, o))| Some(format!("expect[{}]: {}", n + 1, problem(e, o)?)))
                .collect()
        }
    }
}

/// Everything that makes the corpus fail.
fn verdict(scenarios: &[(&str, &str)], manifest: &[&str], pending: &[&str]) -> Vec<String> {
    let mut failures = vec![];
    let ids: Vec<&str> = scenarios.iter().map(|(id, _)| *id).collect();
    if ids != manifest {
        failures.push("`corpus.rs` and the manifest list different scenarios".into());
    }
    for p in pending {
        if !ids.iter().any(|id| is_pending(id, &[p])) {
            failures.push(format!("{p} is pending, but there is no such scenario"));
        }
    }
    for (id, json) in scenarios {
        if serde_json::from_str::<Value>(json).unwrap()["id"] != **id {
            failures.push(format!("{id}: the file has another id"));
        }
        let problems = problems(json);
        match (is_pending(id, pending), problems.is_empty()) {
            (true, true) => failures.push(format!("{id} passes: it is no longer pending")),
            (false, false) => failures.push(format!("{id}: {}", problems.join("\n  "))),
            _ => {}
        }
    }
    failures
}

fn manifest() -> Vec<&'static str> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        #[serde(borrow)]
        scenarios: Vec<&'static str>,
    }
    serde_json::from_str::<Manifest>(MANIFEST)
        .unwrap()
        .scenarios
}

/// The scenarios that must pass.
fn active() -> impl Iterator<Item = (&'static str, &'static str)> {
    SCENARIOS
        .iter()
        .copied()
        .filter(|(id, _)| !is_pending(id, PENDING))
}

#[test]
fn the_corpus_passes_except_what_is_pending() {
    let failures = verdict(SCENARIOS, &manifest(), PENDING);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    println!("{} of {} pass", active().count(), SCENARIOS.len());
}

#[test]
fn the_pace_of_time_changes_nothing() {
    for (id, json) in active() {
        let ticks = run(json, Pace::Ticks, false).unwrap().observed;
        for pace in [Pace::Jumps, Pace::Steps(0.1), Pace::Steps(0.37)] {
            assert_eq!(
                ticks,
                run(json, pace, false).unwrap().observed,
                "{id}, {pace:?}"
            );
        }
    }
}

/// After every tick and every call, one run goes on in a new world, loaded from a save.
#[test]
fn a_save_and_a_load_anywhere_change_nothing() {
    for (id, json) in active() {
        let plain = run(json, Pace::Ticks, false).unwrap();
        let reloaded = run(json, Pace::Ticks, true).unwrap();
        assert_eq!(plain.observed, reloaded.observed, "{id}");
        assert_eq!(plain.hashes, reloaded.hashes, "{id}");
    }
}

/// Changes every value that an expectation asserts, one at a time.
fn spoil(value: &Value) -> Vec<Value> {
    match value {
        Value::Number(n) if n.is_f64() => {
            let n = n.as_f64().unwrap();
            vec![json!(n + 3e-9 * (1.0 + n.abs()))]
        }
        Value::Number(n) => vec![json!(n.as_i64().unwrap() + 1)],
        Value::String(s) => vec![json!(format!("{s}x"))],
        Value::Bool(b) => vec![json!(!b)],
        Value::Array(items) => {
            let mut all = vec![];
            for (n, item) in items.iter().enumerate() {
                all.extend(spoil(item).into_iter().map(|bad| {
                    let mut items = items.clone();
                    items[n] = bad;
                    Value::Array(items)
                }));
                let mut short = items.clone();
                short.remove(n);
                all.push(Value::Array(short));
            }
            let mut long = items.clone();
            long.push(items.first().cloned().unwrap_or(json!({"at": 0})));
            all.push(Value::Array(long));
            all
        }
        Value::Object(fields) => fields
            .iter()
            .flat_map(|(key, field)| {
                spoil(field).into_iter().map(move |bad| {
                    let mut fields = fields.clone();
                    fields[key] = bad;
                    Value::Object(fields)
                })
            })
            .collect(),
        _ => vec![],
    }
}

#[test]
fn a_wrong_expectation_is_a_problem() {
    let mut spoiled = 0;
    for (id, json) in active() {
        let scenario: Value = serde_json::from_str(json).unwrap();
        let observed = run(json, Pace::Jumps, false).unwrap().observed;
        for (expect, seen) in scenario["expect"].as_array().unwrap().iter().zip(observed) {
            for key in [
                "current",
                "base",
                "tags",
                "all_tags",
                "count",
                "outcome",
                "sequence",
                "cues",
                "grants",
                "affordable",
            ] {
                let Some(value) = expect.get(key) else {
                    continue;
                };
                for bad in spoil(value) {
                    let mut expect = expect.clone();
                    expect[key] = bad;
                    assert!(problem(&expect, &seen).is_some(), "{id}: {expect}");
                    spoiled += 1;
                }
            }
        }
    }
    assert!(spoiled > 1000, "{spoiled}");
}

#[test]
fn numbers_are_compared_as_the_corpus_says() {
    let fits = |want: Value, have: Value| problem(&want, &have).is_none();
    let current = |v: f64| json!({"check": "state", "at": 0, "current": {"Health": v}});
    assert!(fits(current(0.0), current(0.9e-9)));
    assert!(!fits(current(0.0), current(1.1e-9)));
    assert!(fits(current(1e6), current(1e6 + 0.9e-3)));
    assert!(!fits(current(1e6), current(1e6 + 1.1e-3)));
    let count = |v: Value| json!({"check": "executions", "effect": "E", "count": v});
    assert!(!fits(count(json!(1)), count(json!(1.000_000_000_1))));
    assert!(!fits(count(json!(1)), count(json!(true))));
    let has = json!({"check": "state", "at": 0, "has_tags": ["State.Burning"]});
    assert!(fits(has.clone(), json!({"all_tags": {"State.Burning": 2}})));
    assert!(!fits(
        has.clone(),
        json!({"all_tags": {"State.Burning": 0}})
    ));
    assert!(!fits(has, json!({"all_tags": {}})));
    let grants = |v: Value| json!({"check": "grants", "at": 0, "grants": [v]});
    let held = json!({"ability": "A", "level": 1, "held_by": "a"});
    let free = json!({"ability": "A", "level": 1});
    assert!(fits(grants(held.clone()), grants(held.clone())));
    assert!(!fits(grants(free), grants(held)));
    // A check that asserts nothing, or something unknown, must not pass.
    assert!(!fits(json!({"check": "state", "at": 0}), json!({})));
    assert!(!fits(
        json!({"check": "state", "at": 0, "mood": 1}),
        json!({"mood": 1})
    ));
}

#[test]
fn the_verdict_notices_what_is_wrong_with_the_lists() {
    let one = &SCENARIOS[..1];
    let id = one[0].0;
    assert_eq!(verdict(one, &[id], &[]), [""; 0]);
    let fails = |scenarios: &[(&str, &str)], manifest: &[&str], pending: &[&str], why: &str| {
        let failures = verdict(scenarios, manifest, pending);
        assert!(failures.iter().any(|f| f.contains(why)), "{failures:?}");
    };
    fails(one, &[id], &[id], "no longer pending");
    fails(one, &[id], &["B"], "no longer pending");
    fails(one, &[id, "B02"], &[], "different scenarios");
    fails(one, &[id], &["Z"], "no such scenario");
    fails(&[("B99", one[0].1)], &["B99"], &[], "another id");
    let broken = one[0].1.replacen("\"current\"", "\"currant\"", 1);
    fails(&[(id, &broken)], &[id], &[], "not supported");
}
