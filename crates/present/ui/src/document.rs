//! What a screen document holds, and how it is checked.

use crate::Names;
use crate::template::{Part, Template};
use serde_json::{Map, Value};
use std::fmt;

/// The most bytes of a document.
pub const MAX_TEXT: usize = 1 << 20;
/// The most nodes of a screen.
pub const MAX_NODES: usize = 512;
/// The most levels of nodes in nodes.
pub const MAX_DEPTH: usize = 32;
/// The most problems that a refusal lists.
const MAX_PROBLEMS: usize = 50;
/// Of a text, in pixels.
const SIZES: std::ops::RangeInclusive<f64> = 4.0..=256.0;
/// Of a box, and of gaps and padding, in pixels.
const MOST_PIXELS: f64 = 8192.0;
const DEFAULT_SIZE: f32 = 18.0;

pub const WHITE: Color = Color([255; 4]);

/// Something wrong in a document: where, as a JSON pointer, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub source: String,
    pub path: String,
    pub message: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}: {}", self.source, self.path, self.message)
    }
}

/// sRGB, and how opaque.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Direction {
    Row,
    #[default]
    Column,
}

/// Where the children go across the direction of their box (`align`), or along it (`justify`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
    /// Across: as wide as the box. Along: the space between the children.
    Stretch,
}

/// The largest value of a bar: a number, or another value.
#[derive(Clone, Debug, PartialEq)]
pub enum Amount {
    Number(f64),
    Value(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Boxes {
        direction: Direction,
        gap: f32,
        align: Align,
        justify: Align,
        children: Vec<Node>,
    },
    Text {
        text: Template,
        size: f32,
        color: Color,
    },
    /// How much of `max` the value `value` is.
    Bar {
        value: String,
        max: Amount,
        color: Color,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Shown only while this flag holds.
    pub when: Option<String>,
    /// Shown only while this flag doesn't hold.
    pub unless: Option<String>,
    /// In pixels. Without one, as large as what is inside.
    pub width: Option<f32>,
    pub height: Option<f32>,
    /// How much of the free space of its box it takes, as in CSS.
    pub grow: f32,
    pub padding: f32,
    pub background: Option<Color>,
    pub content: Content,
}

/// A screen, such as the HUD or the one that says who won.
#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    pub name: String,
    pub root: Node,
}

impl Screen {
    /// Reads a JSON document. `source` names it in problems.
    ///
    /// # Errors
    /// Each problem, up to 50.
    pub fn read(source: &str, text: &str, names: &Names<'_>) -> Result<Self, Vec<Problem>> {
        let mut reader = Reader {
            source,
            names,
            problems: vec![],
            nodes: 0,
        };
        if text.len() > MAX_TEXT {
            reader.add("", format!("a screen has at most {MAX_TEXT} bytes"));
            return Err(reader.problems);
        }
        let value: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(e) => {
                reader.add("", format!("isn't JSON: {e}"));
                return Err(reader.problems);
            }
        };
        let screen = reader.screen(&value);
        match screen {
            Some(screen) if reader.problems.is_empty() => Ok(screen),
            _ => Err(reader.problems),
        }
    }
}

struct Reader<'a> {
    source: &'a str,
    names: &'a Names<'a>,
    problems: Vec<Problem>,
    nodes: usize,
}

/// The keys of every node.
const COMMON: [&str; 7] = [
    "when",
    "unless",
    "width",
    "height",
    "grow",
    "padding",
    "background",
];
const BOXES: [&str; 5] = ["children", "direction", "gap", "align", "justify"];
const TEXT: [&str; 3] = ["text", "size", "color"];
const BAR: [&str; 3] = ["bar", "max", "color"];

impl Reader<'_> {
    fn add(&mut self, path: &str, message: String) {
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(Problem {
                source: self.source.into(),
                path: path.into(),
                message,
            });
        }
    }

    fn screen(&mut self, value: &Value) -> Option<Screen> {
        let Some(map) = value.as_object() else {
            self.add("", "a screen is a map".into());
            return None;
        };
        self.only(map, "", &["kind", "name", "root", "$comment"], "a screen");
        match map.get("kind") {
            Some(Value::String(kind)) if kind == "Screen" => {}
            _ => self.add("/kind", "write `\"kind\": \"Screen\"`".into()),
        }
        let name = self.text(map, "", "name");
        if name.is_none() && !map.contains_key("name") {
            self.add("/name", "a screen needs a `name`".into());
        }
        let Some(root) = map.get("root") else {
            self.add("/root", "a screen needs a `root` node".into());
            return None;
        };
        let root = self.node(root, "/root", 1);
        Some(Screen {
            name: name.unwrap_or_default(),
            root: root?,
        })
    }

    /// Refuses keys that `allowed` doesn't have, such as a misspelt one.
    fn only(&mut self, map: &Map<String, Value>, path: &str, allowed: &[&str], what: &str) {
        for key in map.keys().filter(|key| !allowed.contains(&key.as_str())) {
            let list = allowed.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>();
            let message = format!("{what} has no `{key}`. It can have {}", list.join(", "));
            self.add(&format!("{path}/{}", escape(key)), message);
        }
    }

    fn node(&mut self, value: &Value, path: &str, depth: usize) -> Option<Node> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            if self.nodes == MAX_NODES + 1 {
                self.add(path, format!("a screen has at most {MAX_NODES} nodes"));
            }
            // The screen is refused anyway: reading on would only cost time.
            return None;
        }
        if depth > MAX_DEPTH {
            self.add(path, format!("nodes go at most {MAX_DEPTH} levels deep"));
            return None;
        }
        let Some(map) = value.as_object() else {
            self.add(path, "a node is a map".into());
            return None;
        };
        let kinds = ["children", "text", "bar"].map(|key| map.contains_key(key));
        let (content, own) = match kinds {
            [_, false, false] => (self.boxes(map, path, depth), &BOXES[..]),
            [false, true, false] => (self.text_node(map, path), &TEXT[..]),
            [false, false, true] => (self.bar(map, path), &BAR[..]),
            _ => {
                let message = "a node has `children`, a `text` or a `bar`, only one of them";
                self.add(path, message.into());
                return None;
            }
        };
        let allowed: Vec<&str> = COMMON.iter().chain(own).copied().collect();
        self.only(map, path, &allowed, "this node");
        let when = self.flag(map, path, "when");
        let unless = self.flag(map, path, "unless");
        let width = self.pixels(map, path, "width");
        let height = self.pixels(map, path, "height");
        let grow = self.number(map, path, "grow", 0.0..=100.0).unwrap_or(0.0);
        let padding = self.pixels(map, path, "padding").unwrap_or(0.0);
        let background = self.color(map, path, "background");
        Some(Node {
            when,
            unless,
            width,
            height,
            grow: grow as f32,
            padding,
            background,
            content: content?,
        })
    }

    fn boxes(&mut self, map: &Map<String, Value>, path: &str, depth: usize) -> Option<Content> {
        let direction = match self.choice(map, path, "direction", &["row", "column"]) {
            Some(0) => Direction::Row,
            _ => Direction::Column,
        };
        let aligns = ["start", "center", "end", "stretch"];
        let align = |i| [Align::Start, Align::Center, Align::End, Align::Stretch][i];
        let across = self.choice(map, path, "align", &aligns).map(align);
        let along = self.choice(map, path, "justify", &aligns).map(align);
        let gap = self.pixels(map, path, "gap").unwrap_or(0.0);
        let mut children = vec![];
        match map.get("children") {
            None => {}
            Some(Value::Array(list)) => {
                for (i, child) in list.iter().enumerate() {
                    if self.nodes > MAX_NODES {
                        break;
                    }
                    children.extend(self.node(child, &format!("{path}/children/{i}"), depth + 1));
                }
            }
            Some(_) => self.add(&format!("{path}/children"), "is a list of nodes".into()),
        }
        Some(Content::Boxes {
            direction,
            gap,
            align: across.unwrap_or_default(),
            justify: along.unwrap_or_default(),
            children,
        })
    }

    fn text_node(&mut self, map: &Map<String, Value>, path: &str) -> Option<Content> {
        let names = self.names;
        let text = self.text(map, path, "text")?;
        let text = match Template::parse(&text, |name| {
            names.numbers.contains(&name) || names.texts.contains(&name)
        }) {
            Ok(text) => text,
            Err(why) => {
                let known = list(&[names.numbers, names.texts].concat());
                self.add(&format!("{path}/text"), format!("{why}. Values: {known}"));
                return None;
            }
        };
        for part in &text.0 {
            if let Part::Value { name, decimals } = part
                && *decimals > 0
                && names.texts.contains(&name.as_str())
            {
                let why = format!("`{name}` is words, which have no digits after the point");
                self.add(&format!("{path}/text"), why);
            }
        }
        let size = self.number(map, path, "size", SIZES);
        let color = self.color(map, path, "color").unwrap_or(WHITE);
        Some(Content::Text {
            text,
            size: size.map_or(DEFAULT_SIZE, |size| size as f32),
            color,
        })
    }

    fn bar(&mut self, map: &Map<String, Value>, path: &str) -> Option<Content> {
        let value = self.value_name(map.get("bar")?, &format!("{path}/bar"));
        let max = match map.get("max") {
            None => {
                self.add(&format!("{path}/max"), "a bar needs a `max`".into());
                None
            }
            Some(Value::Number(n)) => match n.as_f64() {
                Some(n) if n > 0.0 && n.is_finite() => Some(Amount::Number(n)),
                _ => {
                    self.add(&format!("{path}/max"), "is above 0".into());
                    None
                }
            },
            Some(other) => self
                .value_name(other, &format!("{path}/max"))
                .map(Amount::Value),
        };
        let color = self.color(map, path, "color").unwrap_or(WHITE);
        Some(Content::Bar {
            value: value?,
            max: max?,
            color,
        })
    }

    fn value_name(&mut self, value: &Value, path: &str) -> Option<String> {
        let numbers = self.names.numbers;
        match value.as_str() {
            Some(name) if numbers.contains(&name) => Some(name.into()),
            _ => {
                let message = format!("{} isn't a value. Values: {}", show(value), list(numbers));
                self.add(path, message);
                None
            }
        }
    }

    fn flag(&mut self, map: &Map<String, Value>, path: &str, key: &str) -> Option<String> {
        let value = map.get(key)?;
        let flags = self.names.flags;
        match value.as_str() {
            Some(name) if flags.contains(&name) => Some(name.into()),
            _ => {
                let message = format!("{} isn't a flag. Flags: {}", show(value), list(flags));
                self.add(&format!("{path}/{key}"), message);
                None
            }
        }
    }

    fn text(&mut self, map: &Map<String, Value>, path: &str, key: &str) -> Option<String> {
        match map.get(key)? {
            Value::String(text) => Some(text.clone()),
            other => {
                let message = format!("is a text, not {}", show(other));
                self.add(&format!("{path}/{key}"), message);
                None
            }
        }
    }

    fn number(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        range: std::ops::RangeInclusive<f64>,
    ) -> Option<f64> {
        let value = map.get(key)?;
        match value.as_f64() {
            Some(n) if range.contains(&n) => Some(n),
            _ => {
                let (low, high) = range.into_inner();
                let message = format!("is a number from {low} to {high}, not {}", show(value));
                self.add(&format!("{path}/{key}"), message);
                None
            }
        }
    }

    fn pixels(&mut self, map: &Map<String, Value>, path: &str, key: &str) -> Option<f32> {
        self.number(map, path, key, 0.0..=MOST_PIXELS)
            .map(|n| n as f32)
    }

    fn choice(
        &mut self,
        map: &Map<String, Value>,
        path: &str,
        key: &str,
        choices: &[&str],
    ) -> Option<usize> {
        let value = map.get(key)?;
        let found = value
            .as_str()
            .and_then(|text| choices.iter().position(|c| *c == text));
        if found.is_none() {
            let message = format!("{} isn't one of {}", show(value), list(choices));
            self.add(&format!("{path}/{key}"), message);
        }
        found
    }

    fn color(&mut self, map: &Map<String, Value>, path: &str, key: &str) -> Option<Color> {
        let value = map.get(key)?;
        let color = value.as_str().and_then(parse_color);
        if color.is_none() {
            let message = format!(
                "{} isn't a color. Write `#rrggbb`, or `#rrggbbaa` for one you can see through",
                show(value)
            );
            self.add(&format!("{path}/{key}"), message);
        }
        color
    }
}

fn parse_color(text: &str) -> Option<Color> {
    let hex = text.strip_prefix('#')?;
    if !matches!(hex.len(), 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let byte = |i: usize| u8::from_str_radix(hex.get(i * 2..i * 2 + 2).unwrap_or("ff"), 16).ok();
    Some(Color([byte(0)?, byte(1)?, byte(2)?, byte(3)?]))
}

/// A value in a message, short.
fn show(value: &Value) -> String {
    let mut text = value.to_string();
    if text.len() > 40 {
        text.truncate(text.floor_char_boundary(40));
        text.push_str("...");
    }
    text
}

fn list(names: &[&str]) -> String {
    if names.is_empty() {
        return "none".into();
    }
    names
        .iter()
        .map(|n| format!("`{n}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// As in a JSON pointer.
fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: Names<'static> = Names {
        numbers: &["health", "maxHealth"],
        flags: &["won"],
        texts: &[],
    };

    fn read(text: &str) -> Result<Screen, Vec<Problem>> {
        Screen::read("ui/hud.json", text, &NAMES)
    }

    /// The places and the messages.
    fn problems(text: &str) -> Vec<(String, String)> {
        let problems = read(text).unwrap_err();
        problems.into_iter().map(|p| (p.path, p.message)).collect()
    }

    fn screen(root: &str) -> String {
        format!(r#"{{ "kind": "Screen", "name": "Hud", "root": {root} }}"#)
    }

    #[test]
    fn a_whole_screen() {
        let text = screen(
            r##"{
                "direction": "row", "gap": 4, "padding": 8, "align": "center",
                "justify": "stretch", "background": "#10203040", "width": 300,
                "children": [
                    { "text": "Health {health}", "size": 24, "color": "#56d65c", "when": "won" },
                    { "bar": "health", "max": "maxHealth", "height": 10, "grow": 1, "unless": "won" },
                    { "bar": "health", "max": 50 },
                    {}
                ]
            }"##,
        );
        let screen = read(&text).unwrap();
        assert_eq!(screen.name, "Hud");
        let root = &screen.root;
        assert_eq!(
            (root.width, root.height, root.padding),
            (Some(300.0), None, 8.0)
        );
        assert_eq!(root.background, Some(Color([0x10, 0x20, 0x30, 0x40])));
        let Content::Boxes {
            direction,
            gap,
            align,
            justify,
            children,
        } = &root.content
        else {
            panic!("{root:?}");
        };
        assert_eq!((*direction, *gap), (Direction::Row, 4.0));
        assert_eq!((*align, *justify), (Align::Center, Align::Stretch));
        assert_eq!(children.len(), 4);
        assert_eq!(children[0].when.as_deref(), Some("won"));
        let Content::Text { text, size, color } = &children[0].content else {
            panic!();
        };
        assert_eq!((*size, *color), (24.0, Color([0x56, 0xd6, 0x5c, 255])));
        assert_eq!(text.0[0], Part::Text("Health ".into()));
        assert_eq!(children[1].unless.as_deref(), Some("won"));
        assert_eq!(children[1].grow, 1.0);
        let max = |i: usize| match &children[i].content {
            Content::Bar { max, color, .. } => {
                assert_eq!(*color, WHITE);
                max.clone()
            }
            other => panic!("{other:?}"),
        };
        assert_eq!(max(1), Amount::Value("maxHealth".into()));
        assert_eq!(max(2), Amount::Number(50.0));
        // An empty map is an empty box, for space.
        assert!(
            matches!(&children[3].content, Content::Boxes { children, .. } if children.is_empty())
        );
    }

    #[test]
    fn defaults() {
        let shown = read(&screen(r#"{ "text": "Hi" }"#)).unwrap();
        let root = &shown.root;
        assert_eq!((root.grow, root.padding, root.background), (0.0, 0.0, None));
        let Content::Text { size, color, .. } = root.content else {
            panic!();
        };
        assert_eq!((size, color), (18.0, WHITE));
        let boxes = read(&screen(r#"{ "children": [] }"#)).unwrap();
        assert!(matches!(
            boxes.root.content,
            Content::Boxes {
                direction: Direction::Column,
                align: Align::Start,
                justify: Align::Start,
                ..
            }
        ));
    }

    #[test]
    fn each_problem_has_its_place() {
        let found = problems(&screen(
            r##"{ "children": [
                { "text": "{helth}" },
                { "bar": "energy", "max": 0 },
                { "text": "a", "colour": "#fff" },
                { "text": "a", "bar": "health" },
                { "text": "a", "size": 1000, "color": "red", "when": "lost" },
                { "children": [], "direction": "up", "width": -1 },
                { "bar": "health" },
                3
            ] }"##,
        ));
        let at: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
        assert_eq!(
            at,
            [
                "/root/children/0/text",
                "/root/children/1/bar",
                "/root/children/1/max",
                "/root/children/2/colour",
                "/root/children/3",
                "/root/children/4/size",
                "/root/children/4/color",
                "/root/children/4/when",
                "/root/children/5/direction",
                "/root/children/5/width",
                "/root/children/6/max",
                "/root/children/7",
            ]
        );
        let says = |i: usize, part: &str| {
            assert!(found[i].1.contains(part), "{}: {}", found[i].0, found[i].1);
        };
        says(0, "no value `helth`. Values: `health`, `maxHealth`");
        says(1, "\"energy\" isn't a value");
        says(3, "this node has no `colour`. It can have");
        says(4, "only one of them");
        says(5, "from 4 to 256");
        says(7, "Flags: `won`");
        says(8, "isn't one of `row`, `column`");
    }

    #[test]
    fn the_document_itself() {
        let at = |text: &str| {
            problems(text)
                .into_iter()
                .map(|(p, _)| p)
                .collect::<Vec<_>>()
        };
        assert_eq!(at("[]"), [""]);
        assert_eq!(at("{"), [""]);
        assert!(problems("{")[0].1.starts_with("isn't JSON"));
        assert_eq!(
            at(r#"{ "kind": "Scene", "root": {}, "a/b": 1 }"#),
            ["/a~1b", "/kind", "/name"]
        );
        assert_eq!(at(r#"{ "kind": "Screen", "name": 3 }"#), ["/name", "/root"]);
        let problem = &read("[]").unwrap_err()[0];
        assert_eq!(problem.to_string(), "ui/hud.json#: a screen is a map");
    }

    #[test]
    fn limits() {
        let deep = (0..MAX_DEPTH).fold(String::from("{}"), |inner, _| {
            format!(r#"{{ "children": [{inner}] }}"#)
        });
        let found = problems(&screen(&deep));
        assert_eq!(found.len(), 1);
        assert!(found[0].1.contains("32 levels"), "{found:?}");

        let many = vec![r#"{ "text": "a" }"#; MAX_NODES].join(",");
        let found = problems(&screen(&format!(r#"{{ "children": [{many}] }}"#)));
        assert_eq!(
            found,
            [(
                "/root/children/511".into(),
                "a screen has at most 512 nodes".into()
            )]
        );
        // Nodes past the limit aren't read, so their own problems don't show.
        let past = format!(r#"{{ "children": [{many}, 3, {{ "children": [3] }}] }}"#);
        let found = problems(&screen(&past));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, "/root/children/511");

        let broken = vec!["3"; 80].join(",");
        let found = problems(&screen(&format!(r#"{{ "children": [{broken}] }}"#)));
        assert_eq!(found.len(), MAX_PROBLEMS);

        let long = format!(r#"{{ "text": "{}" }}"#, "a".repeat(MAX_TEXT));
        assert!(problems(&screen(&long))[0].1.contains("at most"));
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#ff8000"), Some(Color([255, 128, 0, 255])));
        assert_eq!(parse_color("#FF800080"), Some(Color([255, 128, 0, 128])));
        for wrong in [
            "ff8000",
            "#ff80",
            "#ff800",
            "#gg8000",
            "#ff8000ff00",
            "#ffé000",
        ] {
            assert_eq!(parse_color(wrong), None, "{wrong}");
        }
    }
}
