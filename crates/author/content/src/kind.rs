//! The types of documents, and how a document names its own.

use crate::Value;
use crate::report::Problems;
use crate::value::clip;

macro_rules! kinds {
    ($($kind:ident $name:literal $(or $short:literal)?, $file:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum Kind {
            $($kind,)*
        }

        impl Kind {
            pub const ALL: [Self; [$($file),*].len()] = [$(Self::$kind),*];

            /// The value of `kind` in the long form.
            #[must_use]
            pub fn name(self) -> &'static str {
                match self { $(Self::$kind => $name,)* }
            }

            /// The name of the schema, without `.json`.
            #[must_use]
            pub fn schema_name(self) -> &'static str {
                match self { $(Self::$kind => $file,)* }
            }

            /// Finds a kind by its name or its short name (§1.3).
            fn from_name(name: &str) -> Option<Self> {
                match name { $($name $(| $short)? => Some(Self::$kind),)* _ => None }
            }

            pub(crate) fn schema(self) -> &'static str {
                match self {
                    $(Self::$kind => include_str!(concat!(
                        env!("CARGO_MANIFEST_DIR"), "/../../../gates/ugas/schemas/", $file, ".json"
                    )),)*
                }
            }
        }
    };
}

kinds! {
    AttributeSet "AttributeSet", "attribute_set";
    Curve "Curve", "curve";
    GameplayAbility "GameplayAbility" or "Ability", "gameplay_ability";
    GameplayController "GameplayController" or "Controller", "gameplay_controller";
    GameplayEffect "GameplayEffect" or "Effect", "gameplay_effect";
    GameplayTag "TagRegistry", "gameplay_tag";
    GcSnapshot "GCSnapshot", "gc_snapshot";
    InputAction "InputAction", "input_action";
    InputActionSet "InputActionSet", "input_action_set";
    InputMapping "InputMapping", "input_mapping";
    InputModifier "InputModifier", "input_modifier";
    Scene "Scene", "scene";
    WorldSave "WorldSave", "world_save";
}

impl Kind {
    /// The kind whose schema a URL names, whatever comes before `/schemas/`.
    fn from_url(url: &str) -> Option<Self> {
        let (_, file) = url.rsplit_once("/schemas/")?;
        let name = file.strip_suffix(".json")?;
        Self::ALL
            .into_iter()
            .find(|kind| kind.schema_name() == name)
    }

    /// Whether a URL is the published one of this kind's schema, in any version.
    fn has_url(self, url: &str) -> bool {
        let version = url
            .strip_prefix("https://ugas.jbltx.com/")
            .and_then(|rest| rest.strip_suffix(".json"))
            .and_then(|rest| rest.strip_suffix(self.schema_name()))
            .and_then(|rest| rest.strip_suffix("/schemas/"));
        version.is_some_and(|version| !version.is_empty() && !version.contains('/'))
    }
}

/// The kind of a document (§1.3): that of its place, then its `kind`, then its `$schema`.
pub(crate) fn find(
    document: &Value,
    expected: Option<Kind>,
    problems: &mut Problems,
    notes: &mut Problems,
) -> Option<Kind> {
    let Some(map) = document.as_map() else {
        let message = format!("a document is a map, not {}", document.show());
        problems.add("", "type", message);
        return None;
    };
    let names = || {
        Kind::ALL
            .map(|kind| format!("`{}`", kind.name()))
            .join(", ")
    };
    let url = map.get("$schema").and_then(Value::as_text);
    if let Some(value) = map.get("kind") {
        let Some(kind) = value.as_text().and_then(Kind::from_name) else {
            let message = format!(
                "{} isn't a kind of document. Allowed: {}",
                value.show(),
                names()
            );
            problems.add("/kind", "enum", message);
            return None;
        };
        if let Some(expected) = expected.filter(|expected| *expected != kind) {
            let message = format!("only a `{}` is allowed here", expected.name());
            problems.add("/kind", "enum", message);
            return None;
        }
        if let Some(url) = url.filter(|url| !kind.has_url(url)) {
            let message = format!(
                "{:?} isn't the schema of a `{}`: `kind` decides",
                clip(url),
                kind.name()
            );
            notes.add("/$schema", "mismatch", message);
        }
        return Some(kind);
    }
    if expected.is_some() {
        return expected;
    }
    match (map.get("$schema"), url.and_then(Kind::from_url)) {
        (_, Some(kind)) => return Some(kind),
        (None, None) => {
            let message = format!("needs a `kind`. Allowed: {}", names());
            problems.add("", "required", message);
        }
        (Some(schema), None) => {
            let message = format!(
                "{} isn't the schema of a document: write a `kind` instead. Allowed: {}",
                schema.show(),
                names()
            );
            problems.add("/$schema", "pattern", message);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names come from the schemas, so that a new version can't differ from this list.
    #[test]
    fn names_are_those_of_the_schemas() {
        for kind in Kind::ALL {
            let schema: serde_json::Value = serde_json::from_str(kind.schema()).unwrap();
            let property = &schema["properties"]["kind"];
            let one = vec![property["const"].clone()];
            let names = property["enum"].as_array().unwrap_or(&one);
            assert_eq!(names[0], kind.name());
            for name in names {
                assert_eq!(Kind::from_name(name.as_str().unwrap()), Some(kind));
            }
            assert!(names.len() <= 2);
        }
    }

    #[test]
    fn urls() {
        let url = "https://ugas.jbltx.com/v1.0.0/schemas/curve.json";
        assert_eq!(Kind::from_url(url), Some(Kind::Curve));
        assert!(Kind::Curve.has_url(url));
        assert!(!Kind::Scene.has_url(url));
        assert_eq!(Kind::from_url("../schemas/curve.json"), Some(Kind::Curve));
        assert!(!Kind::Curve.has_url("../schemas/curve.json"));
        assert_eq!(Kind::from_url("curve.json"), None);
    }
}
