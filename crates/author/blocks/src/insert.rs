//! Puts an entry at the end of a list in a text, without touching the rest: comments stay.

use saphyr_parser::{Event, Marker, Parser, ScalarStyle};
use toml::Value;

/// Where an entry goes. The places are in bytes.
#[derive(Debug, PartialEq)]
enum Spot {
    /// After the line of `last`, with its `-` below the others.
    Lines { last: usize, column: usize },
    /// Between `[` and `]`.
    Flow { at: usize, is_first: bool },
    /// There is no such list. The document ends at `last`.
    NoList { last: usize, is_flow: bool },
}

/// The text with `value` at the end of the list `key` of a document. `index` counts the documents of
/// the text that aren't empty. The list is made if it isn't there.
///
/// `None` if this can't see how. It doesn't know what a document may hold, so the caller has to read
/// the result again and compare.
pub(crate) fn insert(text: &str, index: usize, key: &str, value: &Value) -> Option<String> {
    // Some editors on Windows write a byte order mark.
    let (mark, text) = match text.strip_prefix('\u{feff}') {
        Some(rest) => ("\u{feff}", rest),
        None => ("", text),
    };
    let line_end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let next_line = |at: usize| match text[at..].find('\n') {
        Some(end) => (at + end + 1, ""),
        None => (text.len(), line_end),
    };
    let json = serde_json::to_string(value).ok()?;
    let (at, new) = match find(text, index, key)? {
        Spot::Lines { last, column } => {
            let (at, before) = next_line(last);
            let mut new = before.to_owned();
            for line in item(value) {
                new += &format!("{:column$}{line}{line_end}", "");
            }
            (at, new)
        }
        Spot::NoList {
            last,
            is_flow: false,
        } => {
            let (at, before) = next_line(last);
            let mut new = format!("{before}{key}:{line_end}");
            for line in item(value) {
                new += &format!("  {line}{line_end}");
            }
            (at, new)
        }
        // JSON is also YAML.
        Spot::Flow { at, is_first } => (at, if is_first { json } else { format!(", {json}") }),
        Spot::NoList {
            last,
            is_flow: true,
        } => (last, format!(", \"{key}\": [{json}]")),
    };
    Some(format!("{mark}{}{new}{}", &text[..at], &text[at..]))
}

fn find(text: &str, index: usize, key: &str) -> Option<Spot> {
    // The library counts characters.
    let places: Vec<usize> = text.char_indices().map(|(at, _)| at).collect();
    let byte = |marker: &Marker| places.get(marker.index()).copied().unwrap_or(text.len());

    let mut documents = 0;
    let mut is_mine = false;
    let mut is_flow = false;
    let mut depth = 0;
    // In the map of the document: whether a key comes next, and whether the last one was ours.
    let (mut wants_key, mut is_key) = (true, false);
    // Where our list starts, and its first entry.
    let mut list = None;
    let mut first = None;
    // The end of the last thing that isn't a comment or a blank line.
    let mut last = 0;
    for event in Parser::new_from_str(text) {
        let (event, span) = event.ok()?;
        let (start, end) = (byte(&span.start), byte(&span.end));
        let opens = matches!(event, Event::SequenceStart(..) | Event::MappingStart(..));
        match &event {
            Event::Scalar(text, ScalarStyle::Plain, 0, None) if text.is_empty() && depth == 0 => {}
            Event::Scalar(..)
            | Event::Alias(_)
            | Event::SequenceStart(..)
            | Event::MappingStart(..) => {
                if depth == 0 {
                    is_mine = documents == index;
                    if is_mine && !matches!(event, Event::MappingStart(..)) {
                        return None;
                    }
                    is_flow = text[start..].starts_with('{');
                    documents += 1;
                }
                if is_mine && depth == 1 && wants_key {
                    is_key = matches!(&event, Event::Scalar(name, ..) if name == key);
                    wants_key = false;
                } else if is_mine && depth == 1 {
                    if is_key && !matches!(event, Event::SequenceStart(..)) {
                        return None;
                    }
                    list = is_key.then_some(start);
                    wants_key = true;
                } else if list.is_some() && depth == 2 && first.is_none() {
                    first = Some(start);
                }
                if opens {
                    depth += 1;
                } else {
                    // A text with `|` ends after its blank lines.
                    last = start + text.get(start..end)?.trim_end().len();
                }
            }
            Event::SequenceEnd | Event::MappingEnd => {
                depth -= 1;
                if let (1, Some(list)) = (depth, list) {
                    return Some(match first {
                        _ if text[list..].starts_with('[') => Spot::Flow {
                            at: if first.is_some() { last } else { list + 1 },
                            is_first: first.is_none(),
                        },
                        first => Spot::Lines {
                            last,
                            column: dash(text, first?)?,
                        },
                    });
                }
                if is_mine && depth == 0 {
                    return Some(Spot::NoList { last, is_flow });
                }
                if text[start..].starts_with([']', '}']) {
                    last = start + 1;
                }
            }
            _ => {}
        }
    }
    None
}

/// The column of the `-` of an entry that starts here, if only spaces are in front of it.
fn dash(text: &str, entry: usize) -> Option<usize> {
    let before = text[..entry].trim_end().strip_suffix('-')?;
    let line = &before[before.rfind('\n').map_or(0, |end| end + 1)..];
    line.bytes().all(|b| b == b' ').then_some(line.len())
}

/// The lines of an entry of a list.
fn item(value: &Value) -> Vec<String> {
    let lines = lines(value).into_iter().enumerate();
    lines
        .map(|(i, line)| format!("{}{line}", if i == 0 { "- " } else { "  " }))
        .collect()
}

fn lines(value: &Value) -> Vec<String> {
    match value {
        Value::Array(items) if !is_short(value) => items.iter().flat_map(item).collect(),
        Value::Table(map) if !map.is_empty() => {
            let entry = |(key, value): (&String, &Value)| {
                let key = scalar(&Value::String(key.clone()));
                if is_short(value) {
                    return vec![format!("{key}: {}", short(value))];
                }
                let inside = lines(value).into_iter().map(|line| format!("  {line}"));
                std::iter::once(format!("{key}:")).chain(inside).collect()
            };
            map.iter().flat_map(entry).collect()
        }
        value => vec![short(value)],
    }
}

/// Whether it fits behind a key: a scalar, something empty, or numbers such as a position.
fn is_short(value: &Value) -> bool {
    match value {
        Value::Array(items) => items.iter().all(|i| i.is_integer() || i.is_float()),
        Value::Table(map) => map.is_empty(),
        _ => true,
    }
}

fn short(value: &Value) -> String {
    match value {
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(scalar).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Table(_) => "{}".into(),
        value => scalar(value),
    }
}

fn scalar(value: &Value) -> String {
    // Some readers take these for `true`, `false` or `null`.
    const WORDS: [&str; 9] = ["true", "false", "null", "yes", "no", "on", "off", "y", "n"];
    if let Value::String(text) = value {
        let is_plain = text.starts_with(|c: char| c.is_ascii_alphabetic())
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/'))
            && !WORDS.iter().any(|word| word.eq_ignore_ascii_case(text));
        if is_plain {
            return text.clone();
        }
    }
    // The texts and numbers of JSON mean the same in YAML.
    serde_json::to_string(value).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value(text: &str) -> Value {
        let table: toml::Table = toml::from_str(&format!("value = {text}")).unwrap();
        table["value"].clone()
    }

    #[test]
    fn an_entry_goes_below_the_last_one_and_comments_stay() {
        let text = "# Top\nname: A\nregions:\n  # First\n  - name: B # yes\n    text: |\n      one\n\n  # Not an entry\n\nother: 1\n";
        let region = value(
            "{ name = \"C\", origin = [0, 0.5, 10], tags = [\"D.E\"], deep = { on = \"on\" } }",
        );
        assert_eq!(
            insert(text, 0, "regions", &region).unwrap(),
            "# Top\nname: A\nregions:\n  # First\n  - name: B # yes\n    text: |\n      one\n  - name: C\n    origin: [0, 0.5, 10]\n    tags:\n      - D.E\n    deep:\n      \"on\": \"on\"\n\n  # Not an entry\n\nother: 1\n"
        );
    }

    #[test]
    fn it_finds_the_document_and_the_end_of_its_lines() {
        let tag = value("\"State.Hot\"");
        let two = "---\nname: A\ntags:\n- X\n---\n---\r\nname: B\r\ntags:\r\n- Y";
        let new = insert(two, 0, "tags", &tag);
        // `\r\n` anywhere counts for the whole text.
        assert_eq!(new.unwrap(), two.replace("- X\n", "- X\n- State.Hot\r\n"));
        assert_eq!(
            insert(two, 1, "tags", &tag).unwrap(),
            format!("{two}\r\n- State.Hot\r\n")
        );
        assert_eq!(insert(two, 2, "tags", &tag), None);
    }

    #[test]
    fn it_writes_json_and_short_lists() {
        let region = value("{ name = \"C\" }");
        for (text, new) in [
            (
                r#"{ "a": [1, [2] ], "z": 1 }"#,
                r#"{ "a": [1, [2], {"name":"C"} ], "z": 1 }"#,
            ),
            (r#"{ "a": [] }"#, r#"{ "a": [{"name":"C"}] }"#),
            (
                "{\n  \"b\": 1\n}\n",
                "{\n  \"b\": 1, \"a\": [{\"name\":\"C\"}]\n}\n",
            ),
            (
                "b: {a: [1]}\na: [x y, z,]\n",
                "b: {a: [1]}\na: [x y, z, {\"name\":\"C\"},]\n",
            ),
            ("b: 1", "b: 1\na:\n  - name: C\n"),
        ] {
            assert_eq!(insert(text, 0, "a", &region).unwrap(), new);
        }
    }

    #[test]
    fn it_gives_up_where_it_sees_no_list() {
        for text in ["a: 1\n", "a:\n", "- a\n", "a", "a: [1\n", ""] {
            assert_eq!(insert(text, 0, "a", &value("1")), None, "{text:?}");
        }
    }
}
