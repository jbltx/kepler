//! Compares observations with expectations, as the README of the corpus says.

use serde_json::Value;

/// Absolute or relative, whichever is larger. For attribute values and times only.
const TOLERANCE: f64 = 1e-9;

fn close(a: f64, b: f64) -> bool {
    let size = if a.abs() > b.abs() { a.abs() } else { b.abs() };
    (a - b).abs() <= TOLERANCE || (a - b).abs() <= TOLERANCE * size
}

/// Every key of an expectation: which observation it is about, and what it asserts.
fn keys(check: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match check {
        "state" => (
            &["at", "after", "before"],
            &["current", "base", "tags", "all_tags", "has_tags"],
        ),
        "grants" => (&["at", "after", "before"], &["grants"]),
        "affordable" => (&["at", "cost", "level"], &["affordable"]),
        "active_cues" => (&["at", "after", "before"], &["cues"]),
        "executions" => (&["effect", "until"], &["count"]),
        "application" => (&["id"], &["outcome"]),
        "events" => (&["effect"], &["sequence"]),
        "cues" => (&["cue"], &["sequence"]),
        _ => return None,
    })
}

/// `tolerant` if the numbers are values or times, not counts.
fn matches(want: &Value, have: &Value, tolerant: bool) -> bool {
    match (want, have) {
        (Value::Number(w), Value::Number(h)) => match (w.as_f64(), h.as_f64()) {
            (Some(w), Some(h)) if tolerant => close(w, h),
            (Some(w), Some(h)) => w == h,
            _ => false,
        },
        (Value::Array(w), Value::Array(h)) => {
            w.len() == h.len() && w.iter().zip(h).all(|(w, h)| matches(w, h, tolerant))
        }
        // An entry may leave a key out, then it isn't compared.
        (Value::Object(w), Value::Object(h)) => w.iter().all(|(key, w)| {
            h.get(key)
                .is_some_and(|h| matches(w, h, tolerant || key == "at"))
        }),
        _ => want == have,
    }
}

/// `None` if the observation is what the scenario expects.
pub fn problem(expect: &Value, seen: &Value) -> Option<String> {
    let check = expect["check"].as_str().unwrap_or_default();
    let Some((about, asserted)) = keys(check) else {
        return Some(format!("not supported: the check `{check}`"));
    };
    let mut asserts = false;
    for (key, want) in expect.as_object()? {
        let key = key.as_str();
        if key == "check" || key == "comment" || about.contains(&key) {
            continue;
        }
        if !asserted.contains(&key) {
            return Some(format!("not supported: `{key}` of the check `{check}`"));
        }
        asserts = true;
        let have = &seen[if key == "has_tags" { "all_tags" } else { key }];
        let fits = if key == "has_tags" {
            let held = |tag: &Value| have[tag.as_str().unwrap_or_default()].as_u64() >= Some(1);
            want.as_array()
                .is_some_and(|tags| !tags.is_empty() && tags.iter().all(held))
        } else if key == "grants" {
            // A `held_by` that an entry leaves out means that no effect holds the grant.
            want == have
        } else {
            matches(want, have, key == "current" || key == "base")
        };
        if !fits {
            return Some(format!("{check} {key}: expected {want}, got {have}"));
        }
    }
    (!asserts).then(|| format!("the check `{check}` asserts nothing"))
}
