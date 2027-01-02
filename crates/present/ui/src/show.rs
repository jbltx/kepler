//! A screen with the values of one moment in it.

use crate::document::{Align, Amount, Color, Content, Direction, Node, Screen};
use std::collections::{BTreeMap, BTreeSet};

/// What the game shows now. It fills them from a snapshot, each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    numbers: BTreeMap<String, f64>,
    flags: BTreeSet<String>,
    texts: BTreeMap<String, String>,
}

impl Values {
    pub fn set_number(&mut self, name: &str, value: f64) {
        self.numbers.insert(name.into(), value);
    }

    /// A value that the game doesn't have now, such as the Energy of somebody without any.
    pub fn clear_number(&mut self, name: &str) {
        self.numbers.remove(name);
    }

    pub fn set_flag(&mut self, name: &str, on: bool) {
        if on {
            self.flags.insert(name.into());
        } else {
            self.flags.remove(name);
        }
    }

    pub fn set_text(&mut self, name: &str, text: &str) {
        self.texts.insert(name.into(), text.into());
    }

    #[must_use]
    pub fn text(&self, name: &str) -> Option<&str> {
        self.texts.get(name).map(String::as_str)
    }

    #[must_use]
    pub fn number(&self, name: &str) -> Option<f64> {
        self.numbers.get(name).copied().filter(|v| v.is_finite())
    }

    #[must_use]
    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }
}

/// A [`Node`] that is shown now, with its text written out.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub grow: f32,
    pub padding: f32,
    pub background: Option<Color>,
    pub content: ShownContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShownContent {
    Boxes {
        direction: Direction,
        gap: f32,
        align: Align,
        justify: Align,
        children: Vec<Shown>,
    },
    Text {
        text: String,
        size: f32,
        color: Color,
    },
    /// `share` is from 0 to 1.
    Bar { share: f32, color: Color },
}

impl Shown {
    /// A text alone, as large as it is.
    #[must_use]
    pub fn text(text: &str, size: f32, color: Color) -> Self {
        Self {
            width: None,
            height: None,
            grow: 0.0,
            padding: 0.0,
            background: None,
            content: ShownContent::Text {
                text: text.into(),
                size,
                color,
            },
        }
    }
}

impl Screen {
    /// The values and flags that it reads, so that a game can work out only those.
    #[must_use]
    pub fn names(&self) -> BTreeSet<&str> {
        let mut names = BTreeSet::new();
        let mut nodes = vec![&self.root];
        while let Some(node) = nodes.pop() {
            names.extend(node.when.iter().chain(&node.unless).map(String::as_str));
            match &node.content {
                Content::Boxes { children, .. } => nodes.extend(children),
                Content::Text { text, .. } => names.extend(text.names()),
                Content::Bar { value, max, .. } => {
                    names.insert(value);
                    if let Amount::Value(max) = max {
                        names.insert(max);
                    }
                }
            }
        }
        names
    }

    /// What to draw now. `None` if the root is hidden.
    #[must_use]
    pub fn show(&self, values: &Values) -> Option<Shown> {
        show(&self.root, values)
    }
}

fn show(node: &Node, values: &Values) -> Option<Shown> {
    if node.when.as_ref().is_some_and(|flag| !values.flag(flag))
        || node.unless.as_ref().is_some_and(|flag| values.flag(flag))
    {
        return None;
    }
    let content = match &node.content {
        Content::Boxes {
            direction,
            gap,
            align,
            justify,
            children,
        } => ShownContent::Boxes {
            direction: *direction,
            gap: *gap,
            align: *align,
            justify: *justify,
            children: children.iter().filter_map(|c| show(c, values)).collect(),
        },
        Content::Text { text, size, color } => ShownContent::Text {
            text: text.fill(|name| values.number(name), |name| values.text(name)),
            size: *size,
            color: *color,
        },
        Content::Bar { value, max, color } => {
            let max = match max {
                Amount::Number(n) => Some(*n),
                Amount::Value(name) => values.number(name),
            };
            let share = match (values.number(value), max) {
                (Some(value), Some(max)) if max > 0.0 => (value / max).clamp(0.0, 1.0),
                _ => 0.0,
            };
            ShownContent::Bar {
                share: share as f32,
                color: *color,
            }
        }
    };
    Some(Shown {
        width: node.width,
        height: node.height,
        grow: node.grow,
        padding: node.padding,
        background: node.background,
        content,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Names, WHITE};

    const NAMES: Names<'static> = Names {
        numbers: &["health", "maxHealth"],
        flags: &["won", "lost"],
        texts: &[],
    };

    fn screen() -> Screen {
        let text = r#"{ "kind": "Screen", "name": "Hud", "root": { "children": [
            { "text": "Health {health} of {maxHealth}", "unless": "lost" },
            { "bar": "health", "max": "maxHealth" },
            { "bar": "health", "max": 50 },
            { "text": "Victory!", "when": "won" }
        ] } }"#;
        Screen::read("hud.json", text, &NAMES).unwrap()
    }

    fn children(shown: Option<Shown>) -> Vec<ShownContent> {
        match shown.unwrap().content {
            ShownContent::Boxes { children, .. } => {
                children.into_iter().map(|c| c.content).collect()
            }
            other => panic!("{other:?}"),
        }
    }

    fn text(text: &str) -> ShownContent {
        Shown::text(text, 18.0, WHITE).content
    }

    fn bar(share: f32) -> ShownContent {
        ShownContent::Bar {
            share,
            color: WHITE,
        }
    }

    #[test]
    fn values_and_flags_decide_what_is_shown() {
        let screen = screen();
        let mut values = Values::default();
        values.set_number("health", 75.0);
        values.set_number("maxHealth", 100.0);
        assert_eq!(
            children(screen.show(&values)),
            [text("Health 75 of 100"), bar(0.75), bar(1.0)]
        );
        values.set_flag("won", true);
        values.set_flag("lost", true);
        values.set_number("health", -5.0);
        assert_eq!(
            children(screen.show(&values)),
            [bar(0.0), bar(0.0), text("Victory!")]
        );
        values.set_flag("won", false);
        values.set_flag("lost", false);
        values.clear_number("maxHealth");
        values.set_number("health", f64::NAN);
        assert_eq!(
            children(screen.show(&values)),
            [text("Health - of -"), bar(0.0), bar(0.0)]
        );
        assert!(!values.flag("won") && values.number("health").is_none());
    }

    /// Words are shown as they are, also with braces in them, and only a text takes them.
    #[test]
    fn a_text_shows_words() {
        let names = Names {
            numbers: &["health"],
            flags: &["won"],
            texts: &["name"],
        };
        let read = |root: &str| {
            let text = format!(r#"{{"kind": "Screen", "name": "Over", "root": {root}}}"#);
            Screen::read("over.json", &text, &names)
        };
        let screen = read(r#"{"text": "{name}: {health:1}", "unless": "won"}"#).unwrap();
        assert_eq!(screen.names(), ["health", "name", "won"].into());
        let mut values = Values::default();
        assert_eq!(screen.show(&values).unwrap().content, text("-: -"));
        values.set_text("name", "{health}");
        values.set_number("health", 2.0);
        assert_eq!(screen.show(&values).unwrap().content, text("{health}: 2.0"));
        for (root, why) in [
            (r#"{"text": "{name:1}"}"#, "no digits after the point"),
            (r#"{"bar": "name", "max": 1}"#, "isn't a value"),
        ] {
            let problems = read(root).unwrap_err();
            assert!(problems[0].message.contains(why), "{}", problems[0]);
        }
        let bar = read(r#"{"bar": "health", "max": "health", "when": "won"}"#).unwrap();
        assert_eq!(bar.names(), ["health", "won"].into());
    }

    #[test]
    fn a_hidden_root_shows_nothing() {
        let json =
            r#"{ "kind": "Screen", "name": "Won", "root": { "text": "Victory!", "when": "won" } }"#;
        let screen = Screen::read("won.json", json, &NAMES).unwrap();
        let mut values = Values::default();
        assert_eq!(screen.show(&values), None);
        values.set_flag("won", true);
        assert_eq!(screen.show(&values).unwrap().content, text("Victory!"));
    }
}
