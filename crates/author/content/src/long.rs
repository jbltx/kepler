//! Rewrites a valid document into its long form, the one that all rules of the specification are
//! about (§1.3).

use crate::names::{bare, each_attribute};
use crate::report::at;
use crate::schema::Schema;
use crate::spelling::Moves;
use crate::{Kind, Map, Value};

/// The long form of a document. It must be valid. `moves` learns where its values were written.
pub(crate) fn long_form(kind: Kind, mut document: Value, moves: &mut Moves) -> Value {
    let schema = crate::schema::of(kind);
    expand(schema, schema, &mut document, &mut String::new(), moves);
    if let Value::Map(map) = &mut document {
        if map.has("kind") {
            map.replace("kind", [("kind".into(), Value::Text(kind.name().into()))]);
        }
        describe(schema, map);
        match kind {
            Kind::GameplayEffect => infer_policy(map),
            Kind::GameplayAbility => effects_as_tasks(map, moves),
            _ => {}
        }
    }
    each_attribute(kind, &mut document, &mut |name, path| {
        let short = bare(name).to_owned();
        if short != *name {
            // The name can be the last step of the path.
            let new = path.strip_suffix(name.as_str());
            let new = new.map_or(path.to_owned(), |map| format!("{map}{short}"));
            moves.with_set(new, path, std::mem::replace(name, short));
        }
    });
    document
}

/// Writes a number or a text as the map that it stands for, wherever the schema allows both.
fn expand(
    root: &'static Schema,
    schema: &'static Schema,
    value: &mut Value,
    path: &mut String,
    moves: &mut Moves,
) {
    let schema = schema.resolve(root);
    if let (Some(key), Value::Number(_) | Value::Text(_)) = (schema.short_key(), &*value) {
        let written = std::mem::replace(value, Value::Null);
        let entries = if key == "type" {
            // A magnitude (§9.4.2).
            moves.expanded(path, "value");
            let scalable = Value::Text("ScalableFloat".into());
            vec![("type".into(), scalable), ("value".into(), written)]
        } else {
            moves.expanded(path, key);
            vec![(key.into(), written)]
        };
        *value = Value::Map(entries.into_iter().collect());
    }
    match value {
        Value::List(items) => {
            if let Some(schema) = &schema.items {
                for (i, item) in items.iter_mut().enumerate() {
                    at(path, &i.to_string(), |path| {
                        expand(root, schema, item, path, moves);
                    });
                }
            }
        }
        Value::Map(map) => {
            for (key, value) in map.entries_mut() {
                if let Some(schema) = schema.of_key(key) {
                    at(path, key, |path| expand(root, schema, value, path, moves));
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
        expand(root, schema, value, path, moves);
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
fn effects_as_tasks(map: &mut Map, moves: &mut Moves) {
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
    for i in 0..effects.len() {
        let old = format!("/effects/{i}");
        let new = format!("/tasks/{i}");
        moves.add(
            format!("{new}/params/effectClass"),
            &format!("{old}/effect"),
        );
        moves.add(new, &old);
    }
    let tasks = Value::List(effects.iter().map(task).collect());
    map.replace("effects", [("tasks".into(), tasks)]);
}
