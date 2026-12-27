//! Rules of the specification about one document that its schemas can't say.

use crate::names::{Target, bare, each_attribute, each_reference};
use crate::read::MAX_KEY;
use crate::report::Problems;
use crate::value::clip;
use crate::{Kind, Value};
use std::collections::BTreeSet;

/// Checks a document that fits its schema.
pub(crate) fn check(kind: Kind, document: &mut Value, problems: &mut Problems) {
    // The names in one map of overrides, which has to change only one attribute per key.
    let mut overrides: BTreeSet<(String, String)> = BTreeSet::new();
    each_attribute(kind, document, &mut |name, path| {
        if name.matches('.').count() > 1 {
            let message = format!(
                "{:?} has more than one dot: write `Attribute` or `Set.Attribute`",
                clip(name)
            );
            problems.add(path, "reference", message);
        } else if kind == Kind::Scene {
            let (map, _) = path.rsplit_once('/').unwrap_or_default();
            let attribute = bare(name);
            if !overrides.insert((map.to_owned(), attribute.to_owned())) {
                let message = format!("`{}` is overridden twice: keep one", clip(attribute));
                problems.add(path, "duplicate", message);
            }
        }
    });

    each_reference(kind, document, &mut |target, name, path| {
        // A tag also stands for all of its parents, so a long one costs its length squared.
        if target == Target::Tag && name.len() > MAX_KEY {
            let message = format!("the tag {:?} has more than {MAX_KEY} bytes", clip(name));
            problems.add(path, "limit", message);
        }
    });

    let list = |keys: [&str; 2]| {
        let mut inner = keys.iter().filter(|key| !key.is_empty());
        let value = inner.try_fold(&*document, |value, key| value.as_map()?.get(key));
        value.and_then(Value::as_list).unwrap_or_default()
    };
    match kind {
        Kind::AttributeSet => unique(list(["attributes", ""]), "attributes", "name", problems),
        Kind::GameplayTag => unique(list(["tags", ""]), "tags", "tag", problems),
        Kind::Curve => {
            // A curve is read between two points that follow each other (§9.4.2).
            let inputs = inputs(list(["points", ""]));
            for (i, pair) in inputs.windows(2).enumerate() {
                if pair[1] <= pair[0] {
                    let message = format!(
                        "{} comes after {}: the points of a curve are in ascending order, each `in` once",
                        pair[1], pair[0]
                    );
                    problems.add(&format!("/points/{}/in", i + 1), "order", message);
                }
            }
        }
        Kind::InputModifier => {
            // These can be in any order, but not two at one place (§11.6).
            let mut seen = BTreeSet::new();
            for (i, input) in inputs(list(["params", "curvePoints"])).iter().enumerate() {
                // Adding zero makes -0 and 0 the same.
                if !seen.insert((input + 0.0).to_bits()) {
                    let path = format!("/params/curvePoints/{i}/in");
                    problems.add(
                        &path,
                        "duplicate",
                        format!("another point is at {input} too"),
                    );
                }
            }
        }
        _ => {}
    }
}

fn inputs(points: &[Value]) -> Vec<f64> {
    let input = |point: &Value| match point.as_map()?.get("in")? {
        Value::Number(input) => Some(*input),
        _ => None,
    };
    points.iter().filter_map(input).collect()
}

/// Checks that no two items of a list have the same name. An item can be the name itself.
fn unique(items: &[Value], list: &str, key: &str, problems: &mut Problems) {
    let mut seen = BTreeSet::new();
    for (i, item) in items.iter().enumerate() {
        let (name, path) = match item.as_map() {
            Some(map) => (map.get(key), format!("/{list}/{i}/{key}")),
            None => (Some(item), format!("/{list}/{i}")),
        };
        let name = name.and_then(Value::as_text);
        if let Some(name) = name.filter(|name| !seen.insert(*name)) {
            let message = format!("{:?} is in the list twice: keep one", clip(name));
            problems.add(&path, "duplicate", message);
        }
    }
}
