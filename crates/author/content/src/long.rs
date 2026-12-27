//! Rewrites a valid document into its long form, the one that all rules of the specification are
//! about (§1.3).

use crate::names::{bare, each_attribute};
use crate::schema::Schema;
use crate::{Kind, Map, Value};

/// The long form of a document. It must be valid.
pub(crate) fn long_form(kind: Kind, mut document: Value) -> Value {
    let schema = crate::schema::of(kind);
    expand(schema, schema, &mut document);
    if let Value::Map(map) = &mut document {
        if map.has("kind") {
            map.replace("kind", [("kind".into(), Value::Text(kind.name().into()))]);
        }
        describe(schema, map);
        match kind {
            Kind::GameplayEffect => infer_policy(map),
            Kind::GameplayAbility => effects_as_tasks(map),
            _ => {}
        }
    }
    each_attribute(kind, &mut document, &mut |name, _| {
        *name = bare(name).to_owned();
    });
    document
}

/// Writes a number or a text as the map that it stands for, wherever the schema allows both.
fn expand(root: &'static Schema, schema: &'static Schema, value: &mut Value) {
    let schema = schema.resolve(root);
    if let (Some(key), Value::Number(_) | Value::Text(_)) = (schema.short_key(), &*value) {
        let written = std::mem::replace(value, Value::Null);
        let entries = if key == "type" {
            // A magnitude (§9.4.2).
            let scalable = Value::Text("ScalableFloat".into());
            vec![("type".into(), scalable), ("value".into(), written)]
        } else {
            vec![(key.into(), written)]
        };
        *value = Value::Map(entries.into_iter().collect());
    }
    match value {
        Value::List(items) => {
            if let Some(schema) = &schema.items {
                items.iter_mut().for_each(|item| expand(root, schema, item));
            }
        }
        Value::Map(map) => {
            for (key, value) in map.entries_mut() {
                if let Some(schema) = schema.of_key(key) {
                    expand(root, schema, value);
                }
            }
        }
        _ => {}
    }
    let mut more: Vec<&'static Schema> = Vec::new();
    for part in [&schema.all_of, &schema.any_of, &schema.one_of] {
        more.extend(part);
    }
    if let Some(condition) = &schema.condition {
        let holds = condition.holds(root, value);
        let next = if holds {
            &schema.then
        } else {
            &schema.otherwise
        };
        more.extend(next.as_deref());
    }
    for schema in more {
        expand(root, schema, value);
    }
}

/// A `description` beside the name belongs to `metadata`, for the types that have it there.
fn describe(schema: &Schema, map: &mut Map) {
    let metadata = schema.properties.get("metadata");
    if !metadata.is_some_and(|metadata| metadata.properties.contains_key("description")) {
        return;
    }
    let Some(description) = map.remove("description") else {
        return;
    };
    match map.get_mut("metadata").and_then(Value::as_map_mut) {
        Some(metadata) => metadata.push("description", description),
        None => {
            let metadata = Map::from_iter([("description".into(), description)]);
            map.push("metadata", Value::Map(metadata));
        }
    }
}

/// An effect without a policy has a duration or is instant (§9.2).
fn infer_policy(map: &mut Map) {
    if !map.has("durationPolicy") {
        let policy = if map.has("duration") {
            "HasDuration"
        } else {
            "Instant"
        };
        map.push("durationPolicy", Value::Text(policy.into()));
    }
}

/// The effects of an ability are tasks that apply them, in the same order (§8.7).
fn effects_as_tasks(map: &mut Map) {
    let Some(Value::List(effects)) = map.get("effects") else {
        return;
    };
    let task = |entry: &Value| {
        let entry = entry.as_map().cloned().unwrap_or_default();
        let on_target = entry.get("target").and_then(Value::as_text) == Some("Target");
        let task = if on_target {
            "ApplyEffectToTarget"
        } else {
            "ApplyEffectToOwner"
        };
        let effect = entry.get("effect").cloned().unwrap_or(Value::Null);
        let params = Map::from_iter([("effectClass".into(), effect)]);
        Value::Map(Map::from_iter([
            ("type".into(), Value::Text(task.into())),
            ("params".into(), Value::Map(params)),
        ]))
    };
    let tasks = Value::List(effects.iter().map(task).collect());
    map.replace("effects", [("tasks".into(), tasks)]);
}
