//! YAML, with the limits and the meaning of scalars that UGAS needs.
//!
//! The library gives events. A tree from a library would already have chosen what `010` means and
//! which of two equal keys to keep.

use crate::read::{MAX_DEPTH, Reader, Stop, TOO_DEEP, TOO_MUCH, cost};
use crate::report::push_step;
use crate::value::clip;
use crate::{Map, Value, scalar};
use saphyr_parser::{Event, Marker, Parser, ScalarStyle, Tag};
use std::collections::{BTreeMap, BTreeSet};

/// A list or a map that isn't complete yet.
struct Open {
    value: Value,
    /// The library's number for its anchor, or 0.
    anchor: usize,
    /// The keys so far, to find a second one quickly.
    seen: BTreeSet<String>,
    key: Key,
    /// The length of the path to it.
    path: usize,
}

/// Where a map is.
enum Key {
    /// A key comes next, or it's a list.
    Next,
    /// A value comes next.
    Is(String),
    /// A value comes next, but its key can't be used.
    Bad,
}

pub(crate) fn read(text: &str, reader: &mut Reader) -> Result<Vec<(usize, Value)>, Stop> {
    let mut documents = Vec::new();
    let mut count = 0;
    let mut empty = false;
    let mut tree = Tree::default();
    let mut parser = Parser::new_from_str(text);
    while let Some(event) = parser.next_event() {
        let (event, span) = event.map_err(|error| {
            // The library looks ahead, so it can see great depth first.
            if error.info().contains("recursion limit") {
                return Stop::limit(TOO_DEEP);
            }
            let place = place(error.marker());
            Stop {
                rule: "syntax",
                message: format!("isn't valid YAML: {} at {place}", error.info()),
            }
        })?;
        match event {
            Event::DocumentStart(_) => {
                reader.problems.document = count;
                reader.path.clear();
                tree = Tree::default();
            }
            Event::DocumentEnd => {
                if let Some(document) = tree.done.take() {
                    documents.push((count, document));
                    count += 1;
                } else if empty {
                    count += 1;
                }
                empty = false;
            }
            Event::Nothing | Event::StreamStart | Event::StreamEnd => {}
            // An empty document, such as after a last `---`, is refused (§1.3). It defines nothing,
            // so the names of the other documents are still sure. A written `null` isn't one.
            Event::Scalar(text, ScalarStyle::Plain, 0, None)
                if text.is_empty() && tree.open.is_empty() =>
            {
                let message = "is empty, and a document is a map: remove the `---` before it";
                reader.problems.add("", "type", message);
                empty = true;
            }
            event => tree.take(event, &span.start, reader)?,
        }
    }
    reader.problems.document = 0;
    Ok(documents)
}

fn place(marker: &Marker) -> String {
    format!("line {} column {}", marker.line(), marker.col() + 1)
}

#[derive(Default)]
struct Tree {
    open: Vec<Open>,
    anchors: BTreeMap<usize, Value>,
    done: Option<Value>,
}

impl Tree {
    fn take(&mut self, event: Event, start: &Marker, reader: &mut Reader) -> Result<(), Stop> {
        match event {
            Event::Scalar(text, style, anchor, tag) => {
                pay(reader, cost(text.len()))?;
                let (value, error) = match scalar(&text, style, tag.as_deref()) {
                    Ok(value) => (value, None),
                    // A guess, to find what else is wrong.
                    Err(error) => (Value::Text(text.to_string()), Some(error)),
                };
                if let Some(error) = error {
                    let message = format!("`{}` at {} {error}", clip(&text), place(start));
                    let path = self.path_of_next(reader);
                    reader.problems.add(&path, "portable", message);
                }
                self.add(value, anchor, start, reader)
            }
            Event::Alias(anchor) => {
                let Some(value) = self.anchors.get(&anchor) else {
                    return Err(Stop {
                        rule: "syntax",
                        message: format!("the alias at {} is inside its own anchor", place(start)),
                    });
                };
                let (size, depth) = measure(value);
                if self.open.len() + depth > MAX_DEPTH {
                    return Err(Stop::limit(TOO_DEEP));
                }
                pay(reader, size)?;
                let value = value.clone();
                self.add(value, 0, start, reader)
            }
            Event::SequenceStart(anchor, tag) => {
                self.check_tag(tag.as_deref(), "seq", start, reader);
                self.begin(Value::List(Vec::new()), anchor, start, reader)
            }
            Event::MappingStart(anchor, tag) => {
                self.check_tag(tag.as_deref(), "map", start, reader);
                self.begin(Value::Map(Map::default()), anchor, start, reader)
            }
            Event::SequenceEnd | Event::MappingEnd => match self.open.pop() {
                Some(open) => {
                    reader.path.truncate(open.path);
                    self.add(open.value, open.anchor, start, reader)
                }
                None => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn begin(
        &mut self,
        value: Value,
        anchor: usize,
        start: &Marker,
        reader: &mut Reader,
    ) -> Result<(), Stop> {
        if self.open.len() == MAX_DEPTH {
            return Err(Stop::limit(TOO_DEEP));
        }
        if self.wants_key() {
            return Err(Stop {
                rule: "portable",
                message: format!(
                    "the key at {} is a list or a map: a key is text",
                    place(start)
                ),
            });
        }
        pay(reader, cost(0))?;
        let path = reader.path.len();
        self.step(&mut reader.path);
        self.open.push(Open {
            value,
            anchor,
            seen: BTreeSet::new(),
            key: Key::Next,
            path,
        });
        Ok(())
    }

    fn wants_key(&self) -> bool {
        let last = self.open.last();
        last.is_some_and(|o| matches!((&o.value, &o.key), (Value::Map(_), Key::Next)))
    }

    /// The path of the value that comes next. For a key, that of its map.
    fn path_of_next(&self, reader: &Reader) -> String {
        let mut path = reader.path.clone();
        self.step(&mut path);
        path
    }

    fn step(&self, path: &mut String) {
        match self.open.last().map(|open| (&open.value, &open.key)) {
            Some((Value::List(items), _)) => push_step(path, &items.len().to_string()),
            Some((_, Key::Is(key))) => push_step(path, key),
            _ => {}
        }
    }

    /// Puts a complete value where it belongs.
    fn add(
        &mut self,
        value: Value,
        anchor: usize,
        start: &Marker,
        reader: &mut Reader,
    ) -> Result<(), Stop> {
        if anchor != 0 {
            pay(reader, measure(&value).0)?;
            self.anchors.insert(anchor, value.clone());
        }
        let wants_key = self.wants_key();
        let Some(open) = self.open.last_mut() else {
            self.done = Some(value);
            return Ok(());
        };
        match &mut open.value {
            Value::List(items) => items.push(value),
            Value::Map(_) if wants_key => {
                open.key = match value {
                    Value::Text(key) if reader.accepts_key(&mut open.seen, &key) => Key::Is(key),
                    Value::Text(_) => Key::Bad,
                    other => {
                        let message = format!(
                            "the key at {} is {}: a key is text, so put it in quotes",
                            place(start),
                            other.show()
                        );
                        reader.problems.add(&reader.path, "portable", message);
                        Key::Bad
                    }
                };
            }
            Value::Map(map) => {
                if let Key::Is(key) = std::mem::replace(&mut open.key, Key::Next) {
                    map.push(key, value);
                }
            }
            _ => unreachable!("only lists and maps are open"),
        }
        Ok(())
    }

    fn check_tag(&self, tag: Option<&Tag>, core: &str, start: &Marker, reader: &mut Reader) {
        if tag.is_some_and(|tag| !(tag.is_yaml_core_schema() && tag.suffix == core)) {
            let message = format!("the tag at {} isn't known: leave it out", place(start));
            reader
                .problems
                .add(&self.path_of_next(reader), "portable", message);
        }
    }
}

fn pay(reader: &mut Reader, cost: usize) -> Result<(), Stop> {
    if reader.pay(cost) {
        Ok(())
    } else {
        Err(Stop::limit(TOO_MUCH))
    }
}

fn scalar(text: &str, style: ScalarStyle, tag: Option<&Tag>) -> Result<Value, String> {
    let as_text = Ok(Value::Text(text.into()));
    let Some(tag) = tag else {
        return if style == ScalarStyle::Plain {
            scalar::plain(text)
        } else {
            as_text
        };
    };
    // `!` alone means text.
    if tag.handle.is_empty() && tag.suffix == "!" {
        return as_text;
    }
    let core = tag.is_yaml_core_schema();
    if core && tag.suffix == "str" {
        return as_text;
    }
    let value = scalar::plain(text)?;
    let fits = core
        && match (tag.suffix.as_str(), &value) {
            ("null", Value::Null) | ("bool", Value::Bool(_)) => true,
            // The way it's written decides, not the value: `1.0` isn't an integer in YAML, and
            // `0x10` isn't a float. Other readers refuse both.
            ("int", Value::Number(_)) => scalar::is_integer(text),
            ("float", Value::Number(_)) => !scalar::is_hex(text),
            _ => false,
        };
    if fits {
        Ok(value)
    } else {
        Err(format!("doesn't fit its tag `{}`", clip(&tag.suffix)))
    }
}

/// The cost of a value with all that it holds, and how deep it is.
fn measure(value: &Value) -> (usize, usize) {
    let (own, inside): (usize, Vec<&Value>) = match value {
        Value::Text(text) => return (cost(text.len()), 0),
        Value::List(items) => (0, items.iter().collect()),
        Value::Map(map) => (
            map.iter().map(|(key, _)| cost(key.len())).sum(),
            map.iter().map(|(_, value)| value).collect(),
        ),
        _ => return (cost(0), 0),
    };
    let start = (own + cost(0), 1);
    inside
        .into_iter()
        .map(measure)
        .fold(start, |(size, depth), (s, d)| (size + s, depth.max(d + 1)))
}
