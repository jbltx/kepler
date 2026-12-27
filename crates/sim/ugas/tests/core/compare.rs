//! Compares observations with expectations, as the README of the corpus says.

use serde_json::{Value, json};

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
            &["at", "after", "before", "controller"],
            &["current", "base", "tags", "all_tags", "has_tags"],
        ),
        "grants" => (&["at", "after", "before"], &["grants"]),
        "affordable" => (&["at", "cost", "level", "controller"], &["affordable"]),
        "active" => (&["at", "ability", "controller"], &["active"]),
        "active_cues" => (&["at", "after", "before", "controller"], &["cues"]),
        "executions" => (&["effect", "until", "controller"], &["count"]),
        "application" | "activation" => (&["id"], &["outcome"]),
        "ungrant" => (&["id"], &["removed"]),
        "events" => (&["effect", "controller"], &["sequence"]),
        "cues" => (&["cue", "controller"], &["sequence"]),
        "load" => (&["id"], &["outcome", "reason"]),
        "advance" => (&["as"], &["outcome", "reason", "issues_grant_handles"]),
        "missed" => (&["as"], &["list", "expirations"]),
        "saved" => (
            &["save"],
            &[
                "effects",
                "base",
                "grants",
                "stream",
                "copies",
                "activation_order",
                "capture_timestamp",
                "last_handles",
            ],
        ),
        _ => return None,
    })
}

/// Always values or times. All else is a count, unless the caller says so.
const TIMES: &[&str] = &[
    "at",
    "first_at",
    "period",
    "remainingDuration",
    "periodElapsed",
];

/// Both have the same keys, and what they hold matches.
fn matches_wholly(want: &Value, have: &Value) -> bool {
    let keys = |value: &Value| {
        let fields = value.as_object()?;
        Some(fields.keys().cloned().collect::<Vec<_>>())
    };
    keys(want) == keys(have) && matches(want, have, false)
}

/// The profile and the increment of a stream aren't compared.
fn stream(document: &Value) -> Value {
    match document.get("stream") {
        Some(stream) => json!({"state": stream["state"], "draws": stream["draws"]}),
        None => Value::Null,
    }
}

/// A record of a document as an expectation writes it.
fn flat(record: &Value, want: &Value) -> Value {
    let mut flat = record.clone();
    let fields = flat.as_object_mut().expect("a record is an object");
    fields.remove("handle");
    fields.remove("activationOrder");
    if let Some(place) = fields.remove("executionPolicyState") {
        fields.insert("queueIndex".into(), place["queueIndex"].clone());
    }
    if let Some(Value::Array(handles)) = fields.get("grantHandles") {
        fields.insert("grantHandles".into(), json!(handles.len()));
    }
    fields.remove("stream");
    // Left out, it asserts nothing.
    if want.get("stream").is_some() {
        fields.insert("stream".into(), stream(record));
    }
    flat
}

fn sorted(handles: impl Iterator<Item = Value>) -> bool {
    let numbers = handles.map(|h| h.as_str().and_then(|h| h.parse::<u64>().ok()));
    numbers.collect::<Vec<_>>().is_sorted()
}

/// Whether a document is what the key of a `saved` check asserts.
fn document_fits(key: &str, want: &Value, document: &Value) -> bool {
    let list = |value: &Value| value.as_array().cloned().unwrap_or_default();
    let sets = list(&document["attributeSets"]);
    let attributes: Vec<Value> = sets.iter().flat_map(|s| list(&s["attributes"])).collect();
    let records = list(&document["activeEffects"]);
    let grants = list(&document["grantedAbilities"]);
    match key {
        "effects" => {
            let want = list(want);
            let pairs = || want.iter().zip(&records);
            want.len() == records.len()
                && pairs().all(|(w, r)| matches_wholly(w, &flat(r, w)))
                && pairs().all(|(_, r)| sorted(list(&r["grantHandles"]).into_iter()))
        }
        "base" => want.as_object().is_some_and(|want| {
            want.iter().all(|(name, want)| {
                let mut found = attributes.iter().filter(|a| a["name"] == **name);
                found
                    .next()
                    .is_some_and(|a| matches(want, &a["baseValue"], true))
            })
        }),
        "grants" => {
            let without_handle = grants.iter().map(|grant| {
                let mut grant = grant.clone();
                grant.as_object_mut().map(|fields| fields.remove("handle"));
                grant
            });
            *want == json!(without_handle.collect::<Vec<_>>())
                && sorted(grants.iter().map(|g| g["handle"].clone()))
        }
        "stream" => *want == stream(document),
        "copies" => *want == json!(attributes.iter().any(|a| a.get("currentValue").is_some())),
        "activation_order" => {
            let mut active = records
                .iter()
                .filter(|r| r["executionPolicyState"]["queueIndex"].as_u64() <= Some(0));
            *want == json!(active.all(|r| r.get("activationOrder").is_some()))
        }
        "capture_timestamp" => matches(want, &document["captureTimestamp"], true),
        "last_handles" => [("effect", "lastEffectHandle"), ("grant", "lastGrantHandle")]
            .iter()
            .filter_map(|(short, long)| Some((want.get(short)?, &document[long])))
            .all(|(want, have)| match want.as_u64() {
                Some(want) => *have == json!(want.to_string()),
                None => *want == *have,
            }),
        _ => false,
    }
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
                .is_some_and(|h| matches(w, h, tolerant || TIMES.contains(&key.as_str())))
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
        } else if check == "grants" {
            // A `held_by` that an entry leaves out means that no effect holds the grant.
            want == have
        } else if check == "saved" {
            document_fits(key, want, &seen["document"])
        } else {
            matches(want, have, key == "current" || key == "base")
        };
        if !fits {
            return Some(format!("{check} {key}: expected {want}, got {have}"));
        }
    }
    if expect.get("reason").is_none() && !seen["reason"].is_null() {
        return Some(format!("{check}: an unexpected reason, {}", seen["reason"]));
    }
    (!asserts).then(|| format!("the check `{check}` asserts nothing"))
}
