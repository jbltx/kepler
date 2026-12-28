//! Checks a tree against the schemas of the specification.
//!
//! This knows the parts of JSON Schema (draft 7) that those schemas use, and refuses to load one
//! that uses more. So a new version of the specification can't bring a rule that nobody checks.

use crate::report::{Problems, push_step};
use crate::value::clip;
use crate::{Kind, Map, Value};
use serde::{Deserialize, Deserializer, de::Error};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default, rename_all = "camelCase")]
pub(crate) struct Schema {
    #[serde(rename = "$ref", deserialize_with = "reference")]
    pub reference: Option<String>,
    #[serde(rename = "type", deserialize_with = "one_or_more")]
    pub types: Vec<Type>,
    #[serde(rename = "enum")]
    pub one_of_values: Option<Vec<Value>>,
    #[serde(rename = "const")]
    pub only: Option<Value>,

    pub required: Vec<String>,
    pub properties: BTreeMap<String, Schema>,
    additional_properties: Option<Other>,
    property_names: Option<Box<Schema>>,
    dependencies: BTreeMap<String, Vec<String>>,

    pub items: Option<Box<Schema>>,
    min_items: Option<usize>,
    max_items: Option<usize>,

    minimum: Option<f64>,
    exclusive_minimum: Option<f64>,
    maximum: Option<f64>,

    min_length: Option<usize>,
    pattern: Option<Pattern>,

    pub all_of: Vec<Schema>,
    pub any_of: Vec<Schema>,
    pub one_of: Vec<Schema>,
    not: Option<Box<Schema>>,
    #[serde(rename = "if")]
    pub condition: Option<Box<Schema>>,
    pub then: Option<Box<Schema>>,
    #[serde(rename = "else")]
    pub otherwise: Option<Box<Schema>>,

    #[serde(rename = "$defs")]
    definitions: BTreeMap<String, Schema>,

    // These say nothing about whether a document is valid.
    #[serde(rename = "$schema")]
    _schema: Option<String>,
    #[serde(rename = "$id")]
    _id: Option<String>,
    #[serde(rename = "title")]
    _title: Option<String>,
    #[serde(rename = "description")]
    _description: Option<String>,
    #[serde(rename = "default")]
    _default: Option<Value>,
}

/// What a map can hold beside its known keys.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Other {
    Anything(bool),
    Values(Box<Schema>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Type {
    Null,
    Boolean,
    Integer,
    Number,
    String,
    Array,
    Object,
}

/// The regular expressions of the schemas. There are only these few, so a library for all others
/// would be a large dependency, and "doesn't match `^[A-Z]...`" would be a worse message.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub(crate) enum Pattern {
    #[serde(rename = r"^[A-Z][a-zA-Z0-9]*(\.[A-Z][a-zA-Z0-9]*)*$")]
    Tag,
    #[serde(rename = r"^Touch\.[A-Z][a-zA-Z0-9]*(\.[A-Z][a-zA-Z0-9]*)*$")]
    Touch,
    #[serde(rename = r"^[^.]*$")]
    NoDot,
    #[serde(rename = r"^(0|[1-9][0-9]*)$")]
    Whole,
    #[serde(rename = r"^[1-9][0-9]*$")]
    Positive,
    #[serde(rename = r"^([1-9][0-9]*)?[13579]$")]
    Odd,
}

impl Pattern {
    fn fits(self, text: &str) -> bool {
        let whole = !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
        match self {
            Self::Tag => text.split('.').all(|part| {
                part.starts_with(|c: char| c.is_ascii_uppercase())
                    && part.bytes().all(|b| b.is_ascii_alphanumeric())
            }),
            Self::Touch => (text.strip_prefix("Touch.")).is_some_and(|rest| Self::Tag.fits(rest)),
            Self::NoDot => !text.contains('.'),
            Self::Whole => whole && (text == "0" || !text.starts_with('0')),
            Self::Positive => whole && !text.starts_with('0'),
            Self::Odd => Self::Positive.fits(text) && text.ends_with(['1', '3', '5', '7', '9']),
        }
    }

    fn expected(self) -> &'static str {
        match self {
            Self::Tag => {
                "a tag such as `State.Stunned`: parts joined by dots, each with ASCII letters and digits and a capital first"
            }
            Self::Touch => "a touch input such as `Touch.Swipe.Left`",
            Self::NoDot => "a name without a dot",
            Self::Whole => "a whole number in quotes, without leading zeros",
            Self::Positive => "a whole number above 0 in quotes, without leading zeros",
            Self::Odd => "an odd whole number in quotes, without leading zeros",
        }
    }
}

fn reference<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let text = String::deserialize(d)?;
    match text.strip_prefix("#/$defs/") {
        Some(name) => Ok(Some(name.into())),
        None => Err(D::Error::custom("only references to `$defs` are known")),
    }
}

fn one_or_more<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Type>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Types {
        One(Type),
        More(Vec<Type>),
    }
    Ok(match Types::deserialize(d)? {
        Types::One(one) => vec![one],
        Types::More(more) => more,
    })
}

/// The schema of a kind of document.
pub(crate) fn of(kind: Kind) -> &'static Schema {
    static SCHEMAS: LazyLock<BTreeMap<Kind, Schema>> = LazyLock::new(|| {
        let load = |kind: Kind| match serde_json::from_str(kind.schema()) {
            Ok(schema) => (kind, schema),
            Err(error) => panic!("the schema of {} can't be used: {error}", kind.name()),
        };
        Kind::ALL.into_iter().map(load).collect()
    });
    &SCHEMAS[&kind]
}

impl Type {
    fn fits(self, value: &Value) -> bool {
        match (self, value) {
            (Self::Integer, Value::Number(n)) => n.fract() == 0.0,
            (Self::Null, Value::Null)
            | (Self::Boolean, Value::Bool(_))
            | (Self::Number, Value::Number(_))
            | (Self::String, Value::Text(_))
            | (Self::Array, Value::List(_))
            | (Self::Object, Value::Map(_)) => true,
            _ => false,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Null => "null",
            Self::Boolean => "true or false",
            Self::Integer => "a whole number",
            Self::Number => "a number",
            Self::String => "text",
            Self::Array => "a list",
            Self::Object => "a map",
        }
    }
}

/// Goes through one document.
pub(crate) struct Checker<'a> {
    pub root: &'static Schema,
    pub problems: &'a mut Problems,
    /// The path to the value.
    pub path: String,
}

/// Why a part of a schema applies to a value.
#[derive(Clone, Copy, Default)]
struct Context<'a> {
    /// Such as ` when "type" is "WaitDelay"`, or empty.
    why: &'a str,
    /// The length of the path to the value that `why` is about.
    why_at: usize,
    /// Keys that the same map lacks and that are already reported.
    missing: &'a [&'a str],
}

impl Schema {
    /// Follows a reference. The words beside a `$ref` don't count in draft 7.
    pub fn resolve(&'static self, root: &'static Schema) -> &'static Schema {
        match &self.reference {
            Some(name) => &root.definitions[name],
            None => self,
        }
    }

    /// The key that a number or a text stands for, where the schema takes a map or one of those.
    pub fn short_key(&self) -> Option<&str> {
        let takes = |t| self.types.contains(&t);
        let short = takes(Type::Object) && (takes(Type::Number) || takes(Type::String));
        short.then(|| self.required.first().map_or("name", String::as_str))
    }

    /// The schema of the value under a key, if there is one.
    pub fn of_key(&'static self, key: &str) -> Option<&'static Schema> {
        let other = match &self.additional_properties {
            Some(Other::Values(schema)) => Some(&**schema),
            _ => None,
        };
        self.properties.get(key).or(other)
    }

    /// Whether a value is valid here.
    pub fn holds(&'static self, root: &'static Schema, value: &Value) -> bool {
        let mut problems = Problems::default();
        let mut checker = Checker {
            root,
            problems: &mut problems,
            path: String::new(),
        };
        checker.check(self, value);
        problems.list.is_empty()
    }

    fn only_requires(&self) -> Option<&[String]> {
        let plain = self.properties.is_empty() && self.types.is_empty();
        (plain && !self.required.is_empty()).then_some(&self.required)
    }

    /// Says in words what this asks of the value called `name`. Empty for the document itself.
    fn describe(&self, name: &str, parts: &mut Vec<String>) {
        let inner = |key: &str| match name {
            "" => key.to_owned(),
            name => format!("{name}/{key}"),
        };
        for key in &self.required {
            if !self.properties.contains_key(key) {
                parts.push(format!("`{}` is written", inner(key)));
            }
        }
        for (key, schema) in &self.properties {
            schema.describe(&inner(key), parts);
        }
        if let Some(only) = &self.only {
            parts.push(format!("`{name}` is {}", only.show()));
        }
        if let Some(values) = &self.one_of_values {
            parts.push(format!("`{name}` is one of {}", list(values)));
        }
        if let Some(least) = self.minimum {
            parts.push(format!("`{name}` is at least {least}"));
        }
        if !self.any_of.is_empty() {
            let any: Vec<String> = self.any_of.iter().map(|s| s.in_words()).collect();
            parts.push(any.join(" or "));
        }
        if let Some(not) = &self.not {
            parts.push(format!("not ({})", not.in_words()));
        }
    }

    fn in_words(&self) -> String {
        let mut parts = Vec::new();
        self.describe("", &mut parts);
        parts.join(" and ")
    }
}

fn list(values: &[Value]) -> String {
    let words: Vec<String> = values.iter().map(Value::show).collect();
    words.join(", ")
}

fn keys<'a>(names: impl IntoIterator<Item = &'a String>) -> String {
    let words: Vec<String> = names.into_iter().map(|name| format!("`{name}`")).collect();
    words.join(", ")
}

impl Checker<'_> {
    pub fn check(&mut self, schema: &'static Schema, value: &Value) {
        self.visit(schema, value, Context::default());
    }

    fn report(&mut self, rule: &'static str, message: String, context: Context) {
        let mut message = message + context.why;
        if !context.why.is_empty() && self.path.len() > context.why_at {
            message += " in the map around it";
        }
        self.problems.add(&self.path, rule, message);
    }

    fn visit(&mut self, schema: &'static Schema, value: &Value, context: Context) {
        if schema.reference.is_some() {
            return self.visit(schema.resolve(self.root), value, Context::default());
        }
        if !schema.types.is_empty() && !schema.types.iter().any(|t| t.fits(value)) {
            let names: Vec<&str> = schema.types.iter().map(|t| t.name()).collect();
            let message = format!("expected {}, not {}", names.join(" or "), value.show());
            // The other rules are about a value of the right type.
            return self.report("type", message, context);
        }
        if let Some(values) = &schema.one_of_values
            && !values.contains(value)
        {
            let message = format!("{} isn't one of {}", value.show(), list(values));
            self.report("enum", message, context);
        }
        if let Some(only) = &schema.only
            && only != value
        {
            let message = format!("must be {}, not {}", only.show(), value.show());
            self.report("const", message, context);
        }
        let mut missing = context.missing.to_vec();
        match value {
            Value::Number(number) => self.number(schema, *number, context),
            Value::Text(text) => self.text(schema, text, context),
            Value::List(items) => self.items(schema, items, context),
            Value::Map(map) => {
                let absent = schema.required.iter().filter(|key| !map.has(key));
                missing.extend(absent.map(String::as_str));
                self.map(schema, map, context);
            }
            Value::Null | Value::Bool(_) => {}
        }
        let context = Context {
            missing: &missing,
            ..context
        };
        for part in &schema.all_of {
            self.visit(part, value, context);
        }
        self.choices(schema, value, context);
        self.conditions(schema, value, context);
    }

    fn number(&mut self, schema: &Schema, number: f64, context: Context) {
        if let Some(least) = schema.minimum.filter(|least| number < *least) {
            let message = format!("{number} is too small: at least {least} is allowed");
            self.report("minimum", message, context);
        }
        if let Some(least) = schema.exclusive_minimum.filter(|least| number <= *least) {
            let message = format!("{number} is too small: it must be more than {least}");
            self.report("exclusiveMinimum", message, context);
        }
        if let Some(most) = schema.maximum.filter(|most| number > *most) {
            let message = format!("{number} is too large: at most {most} is allowed");
            self.report("maximum", message, context);
        }
    }

    fn text(&mut self, schema: &Schema, text: &str, context: Context) {
        if let Some(least) = schema.min_length.filter(|n| text.chars().count() < *n) {
            let message = format!("needs at least {least} characters");
            self.report("minLength", message, context);
        }
        if let Some(pattern) = schema.pattern.filter(|pattern| !pattern.fits(text)) {
            let message = format!("{:?} must be {}", clip(text), pattern.expected());
            self.report("pattern", message, context);
        }
    }

    fn items(&mut self, schema: &'static Schema, items: &[Value], context: Context) {
        let count = items.len();
        if let Some(least) = schema.min_items.filter(|least| count < *least) {
            let message = format!("has {count} items, and at least {least} are needed");
            self.report("minItems", message, context);
        }
        if let Some(most) = schema.max_items.filter(|most| count > *most) {
            let message = format!("has {count} items, and at most {most} are allowed");
            self.report("maxItems", message, context);
        }
        if let Some(schema) = &schema.items {
            for (i, item) in items.iter().enumerate() {
                self.inside(&i.to_string(), schema, item, context);
            }
        }
    }

    fn inside(&mut self, step: &str, schema: &'static Schema, value: &Value, context: Context) {
        let before = self.path.len();
        push_step(&mut self.path, step);
        let missing = &[];
        self.visit(schema, value, Context { missing, ..context });
        self.path.truncate(before);
    }

    fn map(&mut self, schema: &'static Schema, map: &Map, context: Context) {
        for key in &schema.required {
            if !map.has(key) && !context.missing.contains(&key.as_str()) {
                self.report("required", format!("`{key}` is missing"), context);
            }
        }
        for (key, needed) in &schema.dependencies {
            for other in needed.iter().filter(|o| map.has(key) && !map.has(o)) {
                let message = format!("`{key}` needs `{other}` beside it");
                self.report("dependencies", message, context);
            }
        }
        for (key, value) in map.iter() {
            if let Some(names) = &schema.property_names {
                self.key(names.resolve(self.root), key, context);
            }
            if let Some(schema) = schema.of_key(key) {
                self.inside(key, schema, value, context);
            } else if let Some(Other::Anything(false)) = schema.additional_properties {
                let allowed = keys(schema.properties.keys());
                let message = format!("`{}` isn't a key here. Allowed: {allowed}", clip(key));
                self.report("additionalProperties", message, context);
            }
        }
    }

    fn key(&mut self, schema: &Schema, key: &str, context: Context) {
        if let Some(pattern) = schema.pattern.filter(|pattern| !pattern.fits(key)) {
            let message = format!("the key {:?} must be {}", clip(key), pattern.expected());
            self.report("pattern", message, context);
        }
    }

    fn choices(&mut self, schema: &'static Schema, value: &Value, context: Context) {
        for (choices, only_one) in [(&schema.any_of, false), (&schema.one_of, true)] {
            if choices.is_empty() {
                continue;
            }
            let root = self.root;
            let fitting = choices.iter().filter(|s| s.holds(root, value)).count();
            let required: Option<Vec<_>> = choices.iter().map(Schema::only_requires).collect();
            if fitting == 0 {
                if let Some(required) = required {
                    let names: Vec<String> = required.into_iter().map(keys).collect();
                    let message = format!("needs {}", names.join(" or "));
                    self.report("required", message, context);
                } else {
                    let types = choices.iter().flat_map(|s| &s.resolve(root).types);
                    let types = types.map(|t| t.name());
                    let types: Vec<&str> = types.collect();
                    let message = format!("expected {}, not {}", types.join(" or "), value.show());
                    self.report("type", message, context);
                }
            } else if only_one && fitting > 1 {
                let names = keys(required.into_iter().flatten().flatten());
                self.report("oneOf", format!("write only one of {names}"), context);
            }
        }
        if let Some(not) = &schema.not
            && not.holds(self.root, value)
        {
            let holding: Vec<String> = if not.any_of.is_empty() {
                vec![not.in_words()]
            } else {
                let holding = not.any_of.iter().filter(|s| s.holds(self.root, value));
                holding.map(Schema::in_words).collect()
            };
            let message = format!("isn't allowed: {}", holding.join(" and "));
            self.report("not", message, context);
        }
    }

    fn conditions(&mut self, schema: &'static Schema, value: &Value, context: Context) {
        let Some(condition) = &schema.condition else {
            return;
        };
        // A condition on a missing key holds. That is noise once the key itself is reported.
        if let Some(map) = value.as_map()
            && (condition.properties.keys())
                .any(|key| !map.has(key) && context.missing.contains(&key.as_str()))
        {
            return;
        }
        let holds = condition.holds(self.root, value);
        let word = if holds { "when" } else { "unless" };
        let next = if holds {
            &schema.then
        } else {
            &schema.otherwise
        };
        if let Some(next) = next {
            let why = format!(", {word} {}", condition.in_words());
            let context = Context {
                why: &why,
                why_at: self.path.len(),
                ..context
            };
            self.visit(next, value, context);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Goes through a schema and all schemas in it.
    fn each(schema: &'static Schema, visit: &mut impl FnMut(&'static Schema)) {
        visit(schema);
        let one = [
            &schema.property_names,
            &schema.items,
            &schema.not,
            &schema.condition,
            &schema.then,
            &schema.otherwise,
        ];
        let many = [&schema.all_of, &schema.any_of, &schema.one_of];
        let maps = [&schema.properties, &schema.definitions];
        let other = match &schema.additional_properties {
            Some(Other::Values(schema)) => Some(schema),
            _ => None,
        };
        (one.into_iter().flatten().chain(other)).for_each(|s| each(s, visit));
        many.into_iter().flatten().for_each(|s| each(s, visit));
        (maps.into_iter().flat_map(|m| m.values())).for_each(|s| each(s, visit));
    }

    /// The code makes some assumptions about the schemas. A new version must not break them quietly.
    #[test]
    fn the_schemas_are_as_the_code_expects() {
        let mut short = Vec::new();
        for kind in Kind::ALL {
            let root = of(kind);
            let resolve = |s: &'static Schema| s.resolve(root);
            each(root, &mut |schema| {
                if let Some(key) = schema.short_key() {
                    assert!(
                        schema.properties.contains_key(key),
                        "{}: {key}",
                        kind.name()
                    );
                    short.push((kind, key.to_owned()));
                }
                if let Some(name) = &schema.reference {
                    assert!(
                        root.definitions.contains_key(name),
                        "{}: {name}",
                        kind.name()
                    );
                }
                for choices in [&schema.any_of, &schema.one_of] {
                    let required = choices.iter().all(|s| s.only_requires().is_some());
                    let types = choices.iter().all(|s| !resolve(s).types.is_empty());
                    assert!(required || types, "{}: {choices:?}", kind.name());
                }
                // A key is text, so a rule for keys checks a pattern or nothing.
                if let Some(names) = &schema.property_names {
                    let names = resolve(names);
                    let text = names.types == [Type::String];
                    assert!(
                        names.pattern.is_some() || text,
                        "{}: {names:?}",
                        kind.name()
                    );
                }
            });
        }
        short.sort_unstable();
        let known = [
            (Kind::GameplayAbility, "effect"),
            (Kind::GameplayController, "abilityClass"),
            (Kind::GameplayController, "effectClass"),
            (Kind::GameplayController, "name"),
            (Kind::GameplayEffect, "period"),
            (Kind::GameplayEffect, "type"),
            (Kind::GameplayTag, "tag"),
            (Kind::Scene, "effectClass"),
        ];
        assert_eq!(short, known.map(|(kind, key)| (kind, key.to_owned())));
    }

    #[test]
    fn a_schema_with_an_unknown_rule_is_refused() {
        for text in [
            r#"{"multipleOf": 2}"#,
            r#"{"properties": {"a": {"pattern": "^b$"}}}"#,
            r#"{"$ref": "https://example.com/a.json"}"#,
        ] {
            assert!(serde_json::from_str::<Schema>(text).is_err(), "{text}");
        }
    }

    #[test]
    fn patterns() {
        for (pattern, good, bad) in [
            (
                Pattern::Tag,
                &["A", "State.Stunned2"][..],
                &["", "a", "A.", ".A", "A..B", "A.b", "A_", "É", "A\n"][..],
            ),
            (
                Pattern::Touch,
                &["Touch.Tap", "Touch.Swipe.Left"],
                &["Touch", "Touch.", "Tap"],
            ),
            (Pattern::NoDot, &["", "a b"], &["a.b"]),
            (Pattern::Whole, &["0", "10"], &["", "01", "-1", "1.0"]),
            (Pattern::Positive, &["1", "10"], &["", "0", "01"]),
            (Pattern::Odd, &["1", "21"], &["", "2", "01", "a1"]),
        ] {
            assert!(good.iter().all(|text| pattern.fits(text)), "{pattern:?}");
            assert!(!bad.iter().any(|text| pattern.fits(text)), "{pattern:?}");
        }
    }
}
