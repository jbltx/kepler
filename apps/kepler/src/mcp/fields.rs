//! `fields`: what a document of one kind can hold, from the schemas of the UGAS specification.
//!
//! The hub knows no game, so this needs no hub. The schemas are the ones that `kepler-content`
//! checks documents with, and this program has them built in.

use std::fmt::Write as _;

use kepler_content::Kind;
use serde_json::{Map, Value};

macro_rules! schemas {
    ($($name:literal),* $(,)?) => {
        /// The text of a schema, by [`Kind::schema_name`].
        fn text(name: &str) -> Option<&'static str> {
            match name {
                $($name => Some(include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"), "/../../gates/ugas/schemas/", $name, ".json"
                ))),)*
                _ => None,
            }
        }
    };
}

schemas!(
    "attribute_set",
    "curve",
    "gameplay_ability",
    "gameplay_controller",
    "gameplay_effect",
    "gameplay_tag",
    "gc_snapshot",
    "input_action",
    "input_action_set",
    "input_mapping",
    "input_modifier",
    "scene",
    "world_save",
);

/// The most branches of `allOf`, `if` and the like that one place follows. The schemas nest a few.
const DEPTH: usize = 8;

/// The fields at a place in a document of a kind. `at` is like a path into the document, with `/`
/// or `.` between keys. A list stands for each of its items. The error is for the agent.
pub fn describe(kind: &str, at: &str) -> Result<String, String> {
    let (kind, schema) = find(kind)?;
    let mut node = &schema;
    let mut walked = Vec::new();
    for key in at.split(['/', '.']).filter(|key| !key.is_empty()) {
        node = items(&schema, node);
        let is_item = key == "*" || key == "-" || key.bytes().all(|b| b.is_ascii_digit());
        if is_item {
            continue;
        }
        let fields = properties(&schema, node, 0);
        let Some((_, found)) = fields.iter().find(|(name, _)| *name == key) else {
            let place = place(kind, &walked);
            let names: Vec<_> = fields.iter().map(|(name, _)| format!("`{name}`")).collect();
            return Err(match names.is_empty() {
                true => format!("{place} has no fields, so none is named `{key}`"),
                false => format!("{place} has no field `{key}`. It has {}", names.join(", ")),
            });
        };
        node = found;
        walked.push(key);
    }

    let mut text = String::new();
    let shown = resolve(&schema, node);
    let place = place(kind, &walked);
    let node = items(&schema, shown);
    let mut fields = properties(&schema, node, 0);
    // They say what the document is, and the agent knows that.
    fields.retain(|(name, _)| !walked.is_empty() || !matches!(*name, "kind" | "$schema"));
    if fields.is_empty() {
        let _ = writeln!(text, "{place} is {}.", type_of(&schema, shown));
        return Ok(text);
    }
    let each = if std::ptr::eq(node, shown) {
        ""
    } else {
        " (a list, for each item)"
    };
    let _ = writeln!(text, "fields of {place}{each}:");
    let required = required(&schema, node, 0);
    // What a document needs comes first.
    fields.sort_by_key(|(name, _)| !required.contains(name));
    for (name, field) in &fields {
        let field = resolve(&schema, field);
        let need = if required.contains(name) {
            " (required)"
        } else {
            ""
        };
        let _ = write!(text, "  {name}{need}: {}", type_of(&schema, field));
        if let Some(about) = field.get("description").and_then(Value::as_str) {
            let _ = write!(text, ". {about}");
        }
        text.push('\n');
    }
    let deeper = fields.iter().find(|(_, field)| {
        let field = items(&schema, resolve(&schema, field));
        !properties(&schema, field, 0).is_empty()
    });
    if let Some((name, _)) = deeper {
        let path = walked
            .iter()
            .chain([name])
            .copied()
            .collect::<Vec<_>>()
            .join("/");
        let _ = writeln!(
            text,
            "For the fields inside one, give `at`, such as `{path}`."
        );
    }
    Ok(text)
}

fn place(kind: Kind, walked: &[&str]) -> String {
    match walked {
        [] => format!("a `{}`", kind.name()),
        walked => format!("`{}` in a `{}`", walked.join("/"), kind.name()),
    }
}

/// The kind with this name, its short name or the name of its schema, in any case.
fn find(name: &str) -> Result<(Kind, Value), String> {
    for kind in Kind::ALL {
        let schema = text(kind.schema_name()).and_then(|text| serde_json::from_str(text).ok());
        let Some(schema) = schema else { continue };
        let names = names(&schema);
        let is_it = |known: &str| known.eq_ignore_ascii_case(name);
        if is_it(kind.schema_name()) || names.iter().any(|known| is_it(known)) {
            return Ok((kind, schema));
        }
    }
    let all: Vec<_> = Kind::ALL
        .iter()
        .map(|kind| format!("`{}`", kind.name()))
        .collect();
    Err(format!(
        "there is no kind `{name}`. There are {}",
        all.join(", ")
    ))
}

/// What its `kind` can say.
fn names(schema: &Value) -> Vec<&str> {
    let kind = &schema["properties"]["kind"];
    let one = kind.get("const").into_iter();
    let all = one.chain(
        kind.get("enum")
            .and_then(Value::as_array)
            .into_iter()
            .flatten(),
    );
    all.filter_map(Value::as_str).collect()
}

/// Follows `$ref`s inside the schema.
fn resolve<'a>(schema: &'a Value, mut node: &'a Value) -> &'a Value {
    for _ in 0..DEPTH {
        let Some(to) = node.get("$ref").and_then(Value::as_str) else {
            break;
        };
        match to
            .strip_prefix('#')
            .and_then(|pointer| schema.pointer(pointer))
        {
            Some(found) => node = found,
            None => break,
        }
    }
    node
}

/// What each item of a list is. Anything else stays as it is.
fn items<'a>(schema: &'a Value, node: &'a Value) -> &'a Value {
    let node = resolve(schema, node);
    match node.get("items") {
        Some(items) if node.get("properties").is_none() => resolve(schema, items),
        _ => node,
    }
}

/// The branches that can add fields or rules to a place.
fn branches<'a>(schema: &'a Value, node: &'a Value) -> impl Iterator<Item = &'a Value> {
    let lists = ["allOf", "anyOf", "oneOf"].into_iter();
    let lists = lists
        .filter_map(|key| node.get(key).and_then(Value::as_array))
        .flatten();
    let one = ["then", "else"].into_iter().filter_map(|key| node.get(key));
    lists.chain(one).map(|branch| resolve(schema, branch))
}

/// Its fields in the order of the schema, each once.
fn properties<'a>(schema: &'a Value, node: &'a Value, depth: usize) -> Vec<(&'a str, &'a Value)> {
    let node = resolve(schema, node);
    let mut fields: Vec<(&str, &Value)> = Vec::new();
    let own = node.get("properties").and_then(Value::as_object);
    let own = own.into_iter().flat_map(Map::iter);
    fields.extend(own.map(|(name, field)| (name.as_str(), field)));
    if depth < DEPTH {
        for branch in branches(schema, node) {
            for (name, field) in properties(schema, branch, depth + 1) {
                if !fields.iter().any(|(known, _)| *known == name) {
                    fields.push((name, field));
                }
            }
        }
    }
    fields
}

/// The fields that every document needs there. A branch may need more.
fn required<'a>(schema: &'a Value, node: &'a Value, depth: usize) -> Vec<&'a str> {
    let node = resolve(schema, node);
    let own = node
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    let mut all: Vec<_> = own.filter_map(Value::as_str).collect();
    let parts = node
        .get("allOf")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    if depth < DEPTH {
        parts.for_each(|part| all.extend(required(schema, part, depth + 1)));
    }
    all
}

/// Says in a few words what a value can be.
fn type_of(schema: &Value, node: &Value) -> String {
    let node = resolve(schema, node);
    if let Some(only) = node.get("const") {
        return format!("always {only}");
    }
    if let Some(values) = node.get("enum").and_then(Value::as_array) {
        let values: Vec<_> = values.iter().map(Value::to_string).collect();
        return format!("one of {}", values.join(", "));
    }
    let types: Vec<&str> = match node.get("type") {
        Some(Value::String(one)) => vec![one],
        Some(Value::Array(many)) => many.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    let each = |t: &str| match t {
        "array" => {
            let items = node
                .get("items")
                .map_or("anything".into(), |items| type_of(schema, items));
            let count = match (node.get("minItems"), node.get("maxItems")) {
                (Some(min), Some(max)) if min == max => format!("{min} "),
                _ => String::new(),
            };
            format!("a list of {count}{items}")
        }
        "object" => match node.get("additionalProperties") {
            Some(Value::Object(_)) if node.get("properties").is_none() => {
                let values = &node["additionalProperties"];
                format!("a map of names to {}", type_of(schema, values))
            }
            _ => "an object".into(),
        },
        "string" => "text".into(),
        other => other.into(),
    };
    if types.is_empty() {
        return if properties(schema, node, 0).is_empty() {
            "anything".into()
        } else {
            "an object".into()
        };
    }
    types.into_iter().map(each).collect::<Vec<_>>().join(" or ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_a_schema() {
        for kind in Kind::ALL {
            let schema = text(kind.schema_name()).expect("a schema");
            serde_json::from_str::<Value>(schema).unwrap();
            describe(kind.name(), "").unwrap();
        }
    }

    #[test]
    fn a_box_region_has_half_extents() {
        let regions = describe("Scene", "regions").unwrap();
        assert!(regions.starts_with("fields of `regions` in a `Scene` (a list, for each item):"));
        assert!(regions.contains("  shape (required): one of \"Sphere\", \"Box\", \"Capsule\""));
        assert!(
            regions.contains("  halfExtents: a list of 3 number. Box half extents"),
            "{regions}"
        );
        assert!(regions.contains("`regions/filter`"), "{regions}");
        let one = describe("scene", "regions/0").unwrap();
        assert!(
            one.starts_with("fields of `regions` in a `Scene`:\n  name (required)"),
            "{one}"
        );
        assert_eq!(describe("scene", "regions.*").unwrap(), one);
        let top = describe("Scene", "").unwrap();
        assert!(
            top.starts_with("fields of a `Scene`:\n  name (required): text"),
            "{top}"
        );
        assert!(!top.contains("  kind"), "{top}");
        let origin = describe("Scene", "regions/origin").unwrap();
        assert_eq!(
            origin,
            "`regions/origin` in a `Scene` is a list of 3 number.\n"
        );
    }

    #[test]
    fn short_names_and_references() {
        let effect = describe("Effect", "").unwrap();
        assert_eq!(effect, describe("gameplay_effect", "").unwrap());
        assert!(effect.contains("fields of a `GameplayEffect`"), "{effect}");
        // `modifiers` holds `$ref`s.
        let modifiers = describe("GameplayEffect", "modifiers").unwrap();
        assert!(modifiers.contains("(a list, for each item)"), "{modifiers}");
    }

    #[test]
    fn what_is_not_there() {
        let kind = describe("Box", "").unwrap_err();
        assert!(
            kind.starts_with("there is no kind `Box`. There are `AttributeSet`"),
            "{kind}"
        );
        let field = describe("Scene", "regions/size").unwrap_err();
        let has = "`regions` in a `Scene` has no field `size`. It has `appliedEffects`";
        assert!(field.starts_with(has), "{field}");
        let deep = describe("Scene", "name/x").unwrap_err();
        assert_eq!(
            deep,
            "`name` in a `Scene` has no fields, so none is named `x`"
        );
    }
}
