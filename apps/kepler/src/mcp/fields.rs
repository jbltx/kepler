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
        let is_item = key == "*" || key == "-" || key.bytes().all(|b| b.is_ascii_digit());
        if is_item {
            let list = items(&schema, node);
            if std::ptr::eq(list, resolve(&schema, node)) {
                let place = place(kind, &walked);
                return Err(format!("{place} is not a list, so it has no item `{key}`"));
            }
            node = list;
            continue;
        }
        // A list may go without its index.
        node = items(&schema, node);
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
    let rules = merge(rules(&schema, node, 0));
    if !rules.is_empty() {
        let _ = writeln!(text, "rules:");
        rules.iter().for_each(|rule| {
            let _ = writeln!(text, "  {rule}");
        });
    }
    if let Some(caps) = caps(kind, &walked) {
        let _ = writeln!(text, "caps: {caps}");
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

/// What the engine does with a value beyond a bound. The schema can't say it, and a clamp gives
/// no error, so an agent would only see a value that isn't the one it wrote.
fn caps(kind: Kind, walked: &[&str]) -> Option<&'static str> {
    let attributes = matches!(walked, [] | ["attributes"]);
    (kind == Kind::AttributeSet && attributes).then_some(
        "the engine clamps to an attribute's `min` and `max` without an error: the Base Value \
         when it is written, the Current Value each time it is read. So the Base Value can stay \
         beyond a bound that moves later. A text bound names another attribute: `max: MaxHealth` \
         keeps Health at or below MaxHealth, also after an override. `min` wins if they cross.",
    )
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

/// The rules that tie the fields at a place together, such as a field that needs another.
fn rules(schema: &Value, node: &Value, depth: usize) -> Vec<String> {
    let node = resolve(schema, node);
    let mut all: Vec<String> = clause(node, false).into_iter().collect();
    let tied = node.get("dependencies").and_then(Value::as_object);
    for (name, needs) in tied.into_iter().flatten() {
        if let Some(needs) = names_in(needs) {
            all.push(format!("`{name}` needs {}", and(&needs)));
        }
    }
    if let Some(when) = node.get("if").and_then(condition) {
        if let Some(then) = node.get("then").and_then(|then| clause(then, true)) {
            all.push(format!("if {when}: {then}"));
        }
        if let Some(other) = node.get("else").and_then(|other| clause(other, true)) {
            all.push(format!("if not {when}: {other}"));
        }
    }
    let parts = node.get("allOf").and_then(Value::as_array);
    if depth < DEPTH {
        for part in parts.into_iter().flatten() {
            for rule in rules(schema, part, depth + 1) {
                if !all.contains(&rule) {
                    all.push(rule);
                }
            }
        }
    }
    all
}

/// A field, its values and what they ask, or a whole rule.
type Merged<'a> = Result<(&'a str, Vec<&'a str>, &'a str), &'a str>;

/// Says the rules that only differ in the value of one field once, such as
/// ``if `type` is "A" or "B": needs `params` ``.
fn merge(rules: Vec<String>) -> Vec<String> {
    let mut merged: Vec<Merged> = Vec::new();
    for rule in &rules {
        let parts = rule.strip_prefix("if ").and_then(|rest| {
            let (when, then) = rest.split_once(": ")?;
            let (name, value) = when.split_once(" is ")?;
            let simple = name.starts_with('`') && !value.contains(" and ");
            simple.then_some((name, value, then))
        });
        let Some((name, value, then)) = parts else {
            merged.push(Err(rule));
            continue;
        };
        let same = merged.iter_mut().find_map(|known| match known {
            Ok((known, values, asks)) if *known == name && *asks == then => Some(values),
            _ => None,
        });
        match same {
            Some(values) => values.push(value),
            None => merged.push(Ok((name, vec![value], then))),
        }
    }
    let say = |rule: Merged| match rule {
        Ok((name, values, then)) => {
            let values: Vec<_> = values.into_iter().map(str::to_string).collect();
            format!("if {name} is {}: {then}", or(&values))
        }
        Err(whole) => whole.to_string(),
    };
    merged.into_iter().map(say).collect()
}

/// What a part of a schema asks of the fields that a document has, or `None` if it asks nothing
/// that this can say. `required` is shown next to each field, so only a branch says it. Only a
/// branch says the values that its `properties` ask, too: elsewhere they describe the fields.
fn clause(node: &Value, branch: bool) -> Option<String> {
    let mut parts = Vec::new();
    let needs = node.get("required").and_then(names_in).unwrap_or_default();
    if !needs.is_empty() && branch {
        parts.push(format!("needs {}", and(&needs)));
    }
    if let Some(names) = node.get("anyOf").and_then(each_required) {
        parts.push(format!("needs at least one of {}", or(&names)));
    }
    if let Some(names) = node.get("oneOf").and_then(each_required) {
        parts.push(format!("needs exactly one of {}", or(&names)));
    }
    if let Some(not) = node.get("not").and_then(forbids) {
        parts.push(not);
    }
    let values = node.get("properties").and_then(Value::as_object);
    for (name, check) in values.into_iter().flatten().filter(|_| branch) {
        let field = format!("`{name}`");
        // A field that the branch needs is there, so its value is not "if given".
        let given = if needs.contains(&field) {
            ""
        } else {
            " if given"
        };
        if let Some(only) = check.get("const") {
            parts.push(format!("{field} must be {only}{given}"));
        } else if let Some(values) = check.get("enum").and_then(Value::as_array) {
            let values: Vec<_> = values.iter().map(Value::to_string).collect();
            parts.push(format!("{field} must be {}{given}", or(&values)));
        } else if let Some(not) = check.get("not").and_then(forbids) {
            parts.push(format!("{field} {not}"));
        }
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// What a `not` forbids, such as ``must not have `a` ``.
fn forbids(not: &Value) -> Option<String> {
    if let Some(names) = not.get("required").and_then(names_in) {
        return Some(match names.as_slice() {
            [one] => format!("must not have {one}"),
            [_, _] => format!("must not have both {}", and(&names)),
            names => format!("must not have all of {}", and(names)),
        });
    }
    let names = not.get("anyOf").and_then(each_required)?;
    Some(format!("must not have {}", or(&names)))
}

/// The case that an `if` stands for, or `None` if this can't say it in a few words.
fn condition(when: &Value) -> Option<String> {
    let mut parts = Vec::new();
    let checks = when.get("properties").and_then(Value::as_object);
    for (name, check) in checks.into_iter().flatten() {
        if let Some(only) = check.get("const") {
            parts.push(format!("`{name}` is {only}"));
        } else {
            let values = check.get("enum").and_then(Value::as_array)?;
            let values: Vec<_> = values.iter().map(Value::to_string).collect();
            parts.push(format!("`{name}` is {}", or(&values)));
        }
    }
    let has = when.get("required").and_then(names_in).unwrap_or_default();
    let has: Vec<_> = has
        .into_iter()
        .filter(|name| checks.is_none_or(|checks| !checks.contains_key(name.trim_matches('`'))))
        .collect();
    if !has.is_empty() {
        parts.push(format!("it has {}", and(&has)));
    }
    if let Some(none) = when
        .get("not")
        .and_then(|not| not.get("anyOf"))
        .and_then(each_required)
    {
        parts.push(format!("it has no {}", or(&none)));
    }
    (!parts.is_empty()).then(|| parts.join(" and "))
}

/// The names in a list such as `required`, each in backquotes.
fn names_in(list: &Value) -> Option<Vec<String>> {
    let names: Vec<_> = list
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .map(|name| format!("`{name}`"))
        .collect();
    (!names.is_empty()).then_some(names)
}

/// The names in branches that each only need some fields, such as `[{"required": ["a"]}, ...]`.
fn each_required(branches: &Value) -> Option<Vec<String>> {
    let mut all = Vec::new();
    for branch in branches.as_array()? {
        let only_needs = branch.as_object()?.keys().all(|key| key == "required");
        if !only_needs {
            return None;
        }
        all.push(and(&names_in(&branch["required"])?));
    }
    (!all.is_empty()).then_some(all)
}

fn and(names: &[String]) -> String {
    join(names, "and")
}

fn or(names: &[String]) -> String {
    join(names, "or")
}

fn join(names: &[String], word: &str) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} {word} {last}", rest.join(", ")),
    }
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
        if !properties(schema, node, 0).is_empty() {
            return "an object".into();
        }
        // Such as `"oneOf": [{"type": "number"}, {"type": "string"}]`.
        for key in ["oneOf", "anyOf"] {
            let Some(choices) = node.get(key).and_then(Value::as_array) else {
                continue;
            };
            let mut kinds: Vec<String> = Vec::new();
            for choice in choices.iter().map(|choice| type_of(schema, choice)) {
                if choice == "anything" {
                    return choice;
                }
                if !kinds.contains(&choice) {
                    kinds.push(choice);
                }
            }
            if !kinds.is_empty() {
                return kinds.join(" or ");
            }
        }
        return "anything".into();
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

    #[test]
    fn choices_and_conditions() {
        let regions = describe("Scene", "regions").unwrap();
        let rules = "rules:
  needs at least one of `appliedEffects` or `grantedTags`
  if `shape` is \"Sphere\": needs `radius`
  if `shape` is \"Box\": needs `halfExtents`
  if `shape` is \"Capsule\": needs `p0`, `p1` and `radius`
";
        assert!(regions.contains(rules), "{regions}");
        let bindings = describe("InputMapping", "bindings").unwrap();
        let one = "rules:\n  needs exactly one of `inputs` or `compositeInputs`\n";
        assert!(bindings.contains(one), "{bindings}");
        let effect = describe("GameplayEffect", "").unwrap();
        for rule in [
            "  if `durationPolicy` is \"HasDuration\": needs `duration`\n",
            "  if `durationPolicy` is \"Instant\": must not have `grantedTags` or `grantedAbilities`\n",
            "  if it has `expirationEffects`: needs at least one of `durationPolicy` or `duration`\n",
            // A value that a condition asks, apart from the fields that it needs.
            "  if it has `expirationEffects`: `durationPolicy` must be \"HasDuration\" if given\n",
            "  if it has `description`: `metadata` must not have `description`\n",
        ] {
            assert!(effect.contains(rule), "{effect}");
        }
        let ability = describe("GameplayAbility", "").unwrap();
        assert!(
            ability.contains("  must not have both `effects` and `tasks`\n"),
            "{ability}"
        );
        // A field that the branch needs has its value without "if given".
        let check = describe("GameplayAbility", "asyncValidation").unwrap();
        let predicted = "  if `predicted` is true: needs `required`, `required` must be true\n";
        assert!(check.contains(predicted), "{check}");
        // Ten task types need `params`: one line says it.
        let tasks = describe("GameplayAbility", "tasks").unwrap();
        let params = "  if `type` is \"WaitDelay\", \"WaitInputRelease\",";
        assert!(tasks.contains(params), "{tasks}");
        assert_eq!(tasks.matches("needs `params`").count(), 1, "{tasks}");
        // A place without rules says none.
        let top = describe("Scene", "").unwrap();
        assert!(!top.contains("rules:"), "{top}");
    }

    #[test]
    fn caps_are_told() {
        for at in ["", "attributes", "attributes/0"] {
            let set = describe("AttributeSet", at).unwrap();
            assert!(set.contains("\ncaps: the engine clamps"), "{set}");
            assert!(set.contains("the Base Value when it is written"), "{set}");
            assert!(set.contains("Current Value each time it is read"), "{set}");
            assert!(set.contains("Health at or below MaxHealth"), "{set}");
        }
        let min = describe("AttributeSet", "attributes/min").unwrap();
        assert!(!min.contains("caps:"), "{min}");
        let effect = describe("GameplayEffect", "").unwrap();
        assert!(!effect.contains("caps:"), "{effect}");
    }

    #[test]
    fn scalar_choices() {
        let attributes = describe("AttributeSet", "attributes").unwrap();
        assert!(
            attributes.contains("  min: number or text\n"),
            "{attributes}"
        );
        assert!(
            attributes.contains("  max: number or text\n"),
            "{attributes}"
        );
        let min = describe("AttributeSet", "attributes/min").unwrap();
        assert_eq!(
            min,
            "`attributes/min` in a `AttributeSet` is number or text.\n"
        );
    }

    #[test]
    fn only_a_list_has_items() {
        let name = describe("Scene", "name/0").unwrap_err();
        assert_eq!(
            name,
            "`name` in a `Scene` is not a list, so it has no item `0`"
        );
        let top = describe("Scene", "0/regions").unwrap_err();
        assert_eq!(top, "a `Scene` is not a list, so it has no item `0`");
        let twice = describe("Scene", "regions/*/-").unwrap_err();
        assert_eq!(
            twice,
            "`regions` in a `Scene` is not a list, so it has no item `-`"
        );
        // A list still goes without its index.
        assert!(describe("Scene", "regions/filter").is_ok());
        assert!(describe("Scene", "regions/-/filter").is_ok());
    }
}
