//! Where documents name attributes.

use crate::report::at;
use crate::{Kind, Value};

/// The places in a document of a kind. `*` is each item of a list, `=` each key of a map.
const ATTRIBUTES: [(Kind, &[&str]); 8] = [
    (Kind::AttributeSet, &["attributes", "*", "min"]),
    (Kind::AttributeSet, &["attributes", "*", "max"]),
    (
        Kind::GameplayController,
        &["attributeSets", "*", "attributes", "*", "name"],
    ),
    (Kind::GameplayEffect, &["duration", "backingAttribute"]),
    (
        Kind::GameplayEffect,
        &["area", "radius", "backingAttribute"],
    ),
    (Kind::GameplayEffect, &["modifiers", "*", "attribute"]),
    (
        Kind::GameplayEffect,
        &["modifiers", "*", "magnitude", "backingAttribute"],
    ),
    (Kind::Scene, &["placements", "*", "attributeOverrides", "="]),
];

/// `Vitals.Health` names the attribute `Health` (§6.5).
pub(crate) fn bare(name: &str) -> &str {
    name.split_once('.')
        .map_or(name, |(_, attribute)| attribute)
}

/// Runs `visit` with each name of an attribute and its path.
pub(crate) fn each_attribute(
    kind: Kind,
    document: &mut Value,
    visit: &mut dyn FnMut(&mut String, &str),
) {
    for (_, steps) in ATTRIBUTES.iter().filter(|(of, _)| *of == kind) {
        walk(document, steps, &mut String::new(), visit);
    }
}

fn walk(
    value: &mut Value,
    steps: &[&str],
    path: &mut String,
    visit: &mut dyn FnMut(&mut String, &str),
) {
    let Some((step, rest)) = steps.split_first() else {
        if let Value::Text(name) = value {
            visit(name, path);
        }
        return;
    };
    match (value, *step) {
        (Value::List(items), "*") => {
            for (i, item) in items.iter_mut().enumerate() {
                at(path, &i.to_string(), |path| walk(item, rest, path, visit));
            }
        }
        (Value::Map(map), "=") => {
            for (key, _) in map.entries_mut() {
                let step = key.clone();
                at(path, &step, |path| visit(key, path));
            }
        }
        (Value::Map(map), key) => {
            if let Some(value) = map.get_mut(key) {
                at(path, key, |path| walk(value, rest, path, visit));
            }
        }
        _ => {}
    }
}
