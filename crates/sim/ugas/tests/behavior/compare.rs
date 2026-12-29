//! Compares observations with expectations, as the README of the corpus says.

use kepler_math::f64::max;
use serde_json::Value;

/// Equal by the comparison rules of the README: numbers by value whatever their spelling, booleans
/// never numbers, objects by key set and value, arrays in order.
pub fn same(want: &Value, have: &Value) -> bool {
    same_at("", want, have)
}

/// The one field derived from elapsed time, which a runtime may report with binary residue.
const ELAPSED: &str = "state.period.elapsed";

/// As [`same`], for the field at `path`, written `a.b.c`.
fn same_at(path: &str, want: &Value, have: &Value) -> bool {
    match (want, have) {
        (Value::Number(a), Value::Number(b)) if path == ELAPSED => {
            let (a, b) = (
                a.as_f64().unwrap_or(f64::NAN),
                b.as_f64().unwrap_or(f64::NAN),
            );
            (a - b).abs() <= max(1e-9, 1e-9 * max(a.abs(), b.abs()))
        }
        (Value::Number(a), Value::Number(b)) => match (a.as_u64(), b.as_u64()) {
            (Some(a), Some(b)) => a == b,
            _ => a.as_f64() == b.as_f64(),
        },
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_at(path, a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter().all(|(k, a)| {
                    let path = if path.is_empty() {
                        k.clone()
                    } else {
                        format!("{path}.{k}")
                    };
                    b.get(k).is_some_and(|b| same_at(&path, a, b))
                })
        }
        _ => want == have,
    }
}

/// What is wrong with an observation. `None` if it holds every field that `expect` names, with the
/// value it names.
pub fn problem(expect: &Value, observed: &Value) -> Option<String> {
    let Some(fields) = expect.as_object().filter(|f| !f.is_empty()) else {
        return Some("the expectation asserts nothing".into());
    };
    let wrong: Vec<String> = fields
        .iter()
        .filter_map(|(key, want)| match observed.get(key) {
            None => Some(format!("{key} is not observed")),
            Some(have) if !same_at(key, want, have) => {
                Some(format!("{key}: want {want}, have {have}"))
            }
            Some(_) => None,
        })
        .collect();
    (!wrong.is_empty()).then(|| wrong.join("; "))
}
