//! Scenarios of the model `prediction` that the corpus lacks, for faults the adapter had (#799).

use super::problems;
use crate::corpus::RESOURCE;
use serde_json::{Value, json};

/// The problems of a scenario of the model `prediction` with these steps.
fn run(initial: Value, steps: Value) -> Vec<String> {
    let fixture = json!({
        "version": 1,
        "id": "R",
        "model": "prediction",
        "initial": initial,
        "steps": steps,
    });
    problems(&fixture.to_string())
}

fn submit(base: u64, cost: u64) -> Value {
    json!({"op": "submit", "args": {"base": base, "nodes": [{"sub": 0, "parent": null, "cost": cost}]}})
}

#[test]
fn the_state_keeps_the_order_of_the_update_across_activations_and_effects() {
    let steps = json!([
        submit(1, 10),
        submit(2, 20),
        {
            "op": "update",
            "args": {
                "revision": 1,
                "state": {RESOURCE: 90, "cooldowns": ["1:0"], "tags": ["1:0", "server"], "effects": []},
                "outcomes": [],
                "included": [1]
            },
            "expect": {
                "state": {
                    RESOURCE: 70,
                    "cooldowns": ["1:0", "2:0"],
                    "tags": ["1:0", "server", "2:0"],
                    "effects": []
                }
            }
        },
        {
            "op": "update",
            "args": {
                "revision": 2,
                "state": {RESOURCE: 70, "cooldowns": ["1:0", "2:0"], "tags": ["server", "2:0", "1:0"], "effects": []},
                "outcomes": [],
                "included": [2]
            },
            "expect": {
                "state": {
                    RESOURCE: 70,
                    "cooldowns": ["1:0", "2:0"],
                    "tags": ["server", "2:0", "1:0"],
                    "effects": []
                }
            }
        }
    ]);
    assert_eq!(run(json!({}), steps), [""; 0]);
}

#[test]
fn the_state_restarts_an_activation_that_fuel_now_lower_paid_for() {
    let steps = json!([
        {
            "op": "update",
            "args": {
                "revision": 1,
                "state": {RESOURCE: 100, "cooldowns": [], "tags": [], "effects": []},
                "outcomes": []
            }
        },
        submit(1, 50),
        {
            "op": "update",
            "args": {
                "revision": 2,
                "state": {RESOURCE: 50, "cooldowns": ["1:0"], "tags": ["1:0"], "effects": []},
                "outcomes": [],
                "included": [1]
            },
            "expect": {
                "state": {RESOURCE: 50, "cooldowns": ["1:0"], "tags": ["1:0"], "effects": []},
                "journal": []
            }
        }
    ]);
    assert_eq!(run(json!({RESOURCE: 10}), steps), [""; 0]);
}

#[test]
fn decimal_milliseconds_are_whole_microseconds() {
    // 1.001 × 1000 is 1000.9999999999999 in binary.
    assert!((1.001_f64 * 1000.0).fract() != 0.0);
    let steps = json!([
        {"op": "advance", "args": {"milliseconds": 1.001}},
        {"op": "advance", "args": {"milliseconds": 0.003, "simulation_ms": 1.001}, "expect": {"pending": []}}
    ]);
    assert_eq!(run(json!({}), steps), [""; 0]);
}

#[test]
fn a_fraction_of_a_microsecond_is_still_unsupported() {
    for millis in [1.0005, 0.000_1, 1e6 + 0.000_5] {
        let steps = json!([{"op": "advance", "args": {"milliseconds": millis}}]);
        let problems = run(json!({}), steps);
        assert!(
            problems.iter().any(|p| p.contains("a fraction of a µs")),
            "{millis}: {problems:?}"
        );
    }
}
