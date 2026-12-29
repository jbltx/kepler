//! Runs the core corpus of UGAS, `gates/ugas/conformance/core`, and those scenarios of the engine
//! corpus next to it that the arena demo needs.

mod compare;
mod corpus;
mod run;
mod scenario;

use compare::problem;
use corpus::{ENGINE, ENGINE_MANIFEST, MANIFEST, SCENARIOS};
use kepler_ugas::Time;
use kepler_ugas::save::{Snapshot, advance};
use run::{Pace, Reload, run};
use serde_json::{Value, json};

/// What the runtime can't do yet: whole series, numbers, or single ids. If one of these passes, take
/// it out.
const PENDING: &[&str] = &[
    "G",                                              // genre packs
    "S44-a-pack-world-saves-the-attributes-it-keeps", // a genre pack too
];

/// The same for the engine corpus.
const ENGINE_PENDING: &[&str] = &[
    // Genre packs.
    "E03", "E04", "E05", "E06", "E08", "E09", "E17", "E36", "E57",
    // Magnitudes from an attribute.
    "E01", "E02", "E07", "E10", "E11", "E12", "E13", "E14", "E15", "E16", "E54", "E59", "E60",
    "E61", "E68", "E69", "E100", "E101", "E124", "E126",
    // Loading a scene, with its startup tags and overrides.
    "E18", "E19", "E20", "E21", "E22", // Regions.
    "E23", "E24", "E25", "E26", "E27", "E28", "E29", "E30", "E31", "E32", "E33", "E34", "E35",
    "E48", "E66", "E117", // Saves of a whole world.
    "E70", "E71", "E72", "E73", "E74", "E75", "E76", "E77", "E78", "E79", "E80", "E81", "E82",
    "E83", "E84", "E85", "E86", "E87", "E88", "E89", "E90", "E91", "E92", "E93", "E94", "E95",
    "E96", "E97", "E98", "E99", "E118", "E134", "E135", // Effects on an area.
    "E102", "E103", "E104", "E105", "E106", "E107", "E108", "E109", "E110", "E111", "E112", "E113",
    "E114", "E115", "E116", // Waits for a tag.
    "E38",  // Seeds from a prediction.
    "E62", "E64", "E65", "E125",
    // A cause that isn't the target, and what is left of a destroyed controller.
    "E53", "E55", "E56", "E58",
];

fn is_pending(id: &str, pending: &[&str]) -> bool {
    pending.iter().any(|p| {
        let rest = id.strip_prefix(p);
        rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('-') || p.len() == 1)
    })
}

/// What is wrong with a scenario. Empty if it passes.
fn problems(json: &str) -> Vec<String> {
    let expect = serde_json::from_str::<Value>(json).unwrap()["expect"].clone();
    match run(json, Pace::Ticks, Reload::Never) {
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

fn manifest(json: &'static str) -> Vec<&'static str> {
    #[derive(serde::Deserialize)]
    struct Manifest {
        #[serde(borrow)]
        scenarios: Vec<&'static str>,
    }
    serde_json::from_str::<Manifest>(json).unwrap().scenarios
}

/// The engine scenarios that must pass.
fn active_engine() -> impl Iterator<Item = (&'static str, &'static str)> {
    let scenarios = ENGINE.iter().copied();
    scenarios.filter(|(id, _)| !is_pending(id, ENGINE_PENDING))
}

/// The core scenarios that must pass.
fn active() -> impl Iterator<Item = (&'static str, &'static str)> {
    SCENARIOS
        .iter()
        .copied()
        .filter(|(id, _)| !is_pending(id, PENDING))
}

#[test]
fn the_corpus_passes_except_what_is_pending() {
    let failures = verdict(SCENARIOS, &manifest(MANIFEST), PENDING);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    println!("{} of {} pass", active().count(), SCENARIOS.len());
}

#[test]
fn the_engine_corpus_passes_except_what_is_pending() {
    let failures = verdict(ENGINE, &manifest(ENGINE_MANIFEST), ENGINE_PENDING);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    println!("{} of {} pass", active_engine().count(), ENGINE.len());
}

#[test]
fn the_pace_of_time_changes_nothing() {
    for (id, json) in active().chain(active_engine()) {
        let ticks = run(json, Pace::Ticks, Reload::Never).unwrap().observed;
        for pace in [Pace::Jumps, Pace::Steps(0.1), Pace::Steps(0.37)] {
            assert_eq!(
                ticks,
                run(json, pace, Reload::Never).unwrap().observed,
                "{id}, {pace:?}"
            );
        }
    }
}

/// After every tick and every call, one run goes on in a new world, loaded from a save.
#[test]
fn a_save_and_a_load_anywhere_change_nothing() {
    for (id, json) in active().chain(active_engine()) {
        let plain = run(json, Pace::Ticks, Reload::Never).unwrap();
        let reloaded = run(json, Pace::Ticks, Reload::World).unwrap();
        assert_eq!(plain.observed, reloaded.observed, "{id}");
        assert_eq!(plain.hashes, reloaded.hashes, "{id}");
    }
}

/// The round-trip pass of the corpus. Also for the scenarios that have documents of their own.
#[test]
fn a_document_at_any_instant_changes_nothing() {
    for (id, json) in active() {
        let plain = run(json, Pace::Ticks, Reload::Never).unwrap();
        let reloaded = run(json, Pace::Ticks, Reload::Document).unwrap();
        assert_eq!(plain.observed, reloaded.observed, "{id}");
        for (plain, reloaded) in plain.moments.iter().zip(&reloaded.moments) {
            assert_eq!(plain.document, reloaded.document, "{id}, {:?}", plain.at);
        }
    }
}

/// A document without what an advance leaves as it was: the writes, and the streams that they draw
/// from.
fn structure(document: &Snapshot) -> Snapshot {
    let mut document = document.clone();
    for attribute in document
        .attribute_sets
        .iter_mut()
        .flat_map(|s| &mut s.attributes)
    {
        attribute.base_value = 0.0;
        attribute.current_value = None;
    }
    for record in &mut document.active_effects {
        record.stream = None;
        if let Some(state) = &mut record.periodic_state {
            state.execution_count = 0;
        }
    }
    document
}

/// The advance pass of the corpus: between two calls, an advance gives what the world does, at once
/// and in small steps.
#[test]
fn time_away_is_like_time_in_the_world() {
    let mut compared = 0;
    for (id, json) in active() {
        // An advance only lists the effects that these apply.
        if json.contains("expirationEffects") {
            continue;
        }
        let run = run(json, Pace::Jumps, Reload::Never).unwrap();
        for (n, start) in run.moments.iter().enumerate() {
            let quiet = run.moments[n + 1..].iter().take_while(|m| !m.has_calls);
            for end in quiet {
                let away = end.at.seconds() - start.at.seconds();
                let whole = advance(&run.content, &start.document, away, None).unwrap();
                let live = structure(&end.document);
                assert_eq!(structure(&whole.document), live, "{id}, {away} s");

                let mut listed: Vec<&str> = vec![];
                for missed in &whole.executions {
                    let name = missed.record.effect_class.as_str();
                    listed.extend((0..missed.count).map(|_| name));
                }
                let seen = run.executions.iter();
                let seen = seen.filter(|(at, _)| start.at < *at && *at <= end.at);
                let mut seen: Vec<&str> = seen.map(|(_, effect)| effect.as_str()).collect();
                listed.sort_unstable();
                seen.sort_unstable();
                assert_eq!(listed, seen, "{id}, {away} s");

                let (mut steps, mut left) = (start.document.clone(), away);
                let mut count = 0;
                while left > 0.0 {
                    let step = if left > 0.07 { 0.07 } else { left };
                    let next = advance(&run.content, &steps, step, None).unwrap();
                    count += next.executions.iter().map(|e| e.count).sum::<u64>();
                    steps = next.document;
                    left = Time::from_seconds(left - step).unwrap().seconds();
                }
                assert_eq!(steps, whole.document, "{id}, {away} s in steps");
                assert_eq!(count, seen.len() as u64, "{id}, {away} s in steps");
                compared += 1;
            }
        }
    }
    println!("{compared} stretches of time");
    assert!(compared > 300, "{compared}");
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
    for (id, json) in active().chain(active_engine()) {
        let scenario: Value = serde_json::from_str(json).unwrap();
        let observed = run(json, Pace::Jumps, Reload::Never).unwrap().observed;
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
                "active",
                "removed",
                "list",
                "expirations",
                "effects",
                "stream",
                "copies",
                "activation_order",
                "capture_timestamp",
                "last_handles",
                "reason",
                "issues_grant_handles",
            ] {
                let Some(value) = expect.get(key) else {
                    continue;
                };
                let mut wrong = spoil(value);
                // A record that says less asserts that the document has less.
                if let ("effects", Some(first)) = (key, value.get(0)) {
                    for field in first.as_object().unwrap().keys().filter(|f| *f != "stream") {
                        let mut less = value.clone();
                        less[0].as_object_mut().unwrap().remove(field);
                        wrong.push(less);
                    }
                }
                for bad in wrong {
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
