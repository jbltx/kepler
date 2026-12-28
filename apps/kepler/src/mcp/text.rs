//! What the model reads.
//!
//! It fills the agent's context, so each part has a limit, and says what was left out.

use std::fmt::Write as _;

use kepler_protocol::{
    Path, Sequence,
    edit::Outcome,
    hub::{Brief, Entry, Reply},
};
use serde_json::Value;

use crate::{
    show::{self, Format, harmless, quote, quote_path},
    workspace::Inside,
};

/// The most bytes in a reply without its news. Claude Code warns at 10,000 tokens.
const REPLY: usize = 24 << 10;
/// The most bytes of news in one result. The first entry always comes.
const NEWS: usize = 8 << 10;
/// The most bytes of one entry. A message of an agent has at most 8 KiB, so it fits.
const LINE: usize = 12 << 10;
/// The most bytes in one list of a brief.
const LIST: usize = 5 << 10;
/// The most bytes of keys that stand for a large object.
const KEYS: usize = 2 << 10;
/// The fewest bytes of a string that are worth a part of their own.
const PART: usize = 1 << 10;

fn cut(mut text: String, most: usize) -> String {
    if text.len() > most {
        let size = text.len();
        text.truncate(text.floor_char_boundary(most));
        let _ = write!(text, " ... (cut here, it has {size} bytes)");
    }
    text
}

/// A long answer, such as an audit, cut to the size of a reply.
pub fn long(text: String) -> String {
    cut(text, REPLY)
}

fn line(text: &str) -> String {
    cut(harmless(Format::Text, text.trim_end()), LINE) + "\n"
}

fn entry_line(entry: &Entry) -> String {
    let mut text = String::new();
    show::describe(&mut text, entry);
    line(&text)
}

/// The answer of the hub, and what to do next. Also the log entries that it shows.
///
/// Long strings start at byte `from`.
pub fn reply(reply: &Reply, inside: Option<Inside>, from: usize) -> (String, Vec<Sequence>) {
    let mut told = Vec::new();
    let mut text = match reply {
        Reply::Brief { brief } => self::brief(brief, &mut told),
        Reply::Documents { documents, .. } => list_documents(documents),
        reply => {
            let mut room = REPLY;
            let described =
                show::describe_reply(reply, &mut |value| value_in(value, &mut room, from));
            described.unwrap_or_else(|e| format!("the hub's answer can't be shown: {e}\n"))
        }
    };
    text = cut(text, REPLY + (4 << 10));
    if !text.ends_with('\n') {
        text.push('\n');
    }
    if let Some(inside) = inside {
        text = inside.explain(reply, text);
    }
    match reply {
        Reply::Edited {
            outcome: Outcome::Conflict { revision, .. },
        } if inside.is_none() => {
            let _ = writeln!(
                text,
                "Decide again with these values. If you still want the edit, send it with base {}.",
                revision.0
            );
        }
        Reply::Claimed { shared_with, .. } if !shared_with.is_empty() => {
            text += "Others work there too. Tell them with `say` what you plan.\n";
        }
        _ => {}
    }
    (text, told)
}

fn value_in(value: &Value, room: &mut usize, from: usize) -> String {
    let text = show::show_value(value);
    let text = match value {
        Value::String(string) if from > 0 || text.len() > *room => {
            part(string, from, *room).unwrap_or_else(|| outline(value, text.len()))
        }
        _ if text.len() <= *room => text,
        _ => outline(value, text.len()),
    };
    *room = room.saturating_sub(text.len());
    text
}

/// The part of a long string from byte `from` that fits into `room`, and where the rest starts.
/// `None` if too little fits.
fn part(string: &str, from: usize, room: usize) -> Option<String> {
    // For the note at the end.
    let most = room.checked_sub(100).filter(|&most| most >= PART)?;
    let size = string.len();
    let start = string.floor_char_boundary(from.min(size));
    let show = |end: usize| show::show_value(&Value::String(string[start..end].into()));
    // A shown string is never shorter than its bytes, so no end past this one fits.
    let upper = string.floor_char_boundary(start.saturating_add(most).min(size));
    let ends: Vec<_> = string[start..upper]
        .char_indices()
        .map(|(i, c)| start + i + c.len_utf8())
        .collect();
    // Escapes take more room than the bytes themselves, up to six times.
    let fit = ends.partition_point(|&end| show(end).len() <= most);
    // At least one character, so that `from` always moves on.
    let mut end = match fit.checked_sub(1) {
        Some(last) => ends[last],
        None => string[start..]
            .chars()
            .next()
            .map_or(start, |c| start + c.len_utf8()),
    };
    let shown = show(end);
    // A whole line reads better, if one ends in the second half.
    let shown = match string[start..end].rfind('\n') {
        Some(i) if end < size && i + 1 > (end - start) / 2 => {
            end = start + i + 1;
            show::show_value(&Value::String(string[start..end].into()))
        }
        _ => shown,
    };
    Some(if end < size {
        format!("{shown} (bytes {start} to {end} of {size}. Read the rest with `from` {end})")
    } else {
        format!("{shown} (bytes {start} to {end} of {size}, the end)")
    })
}

/// Stands for a value that is too large.
fn outline(value: &Value, size: usize) -> String {
    match value {
        Value::Object(map) => {
            let (mut keys, mut shown) = (String::new(), 0);
            for key in map.keys() {
                // As in a path.
                let key = key.replace('~', "~0").replace('/', "~1");
                let key = quote(&harmless(Format::Text, &key));
                if keys.len() + key.len() > KEYS {
                    break;
                }
                let _ = write!(keys, " {key}");
                shown += 1;
            }
            let more = match map.len() - shown {
                0 => String::new(),
                more => format!(" and {more} more"),
            };
            format!("(too large to show, {size} bytes. Read fewer of its keys:{keys}{more})")
        }
        Value::Array(items) => format!(
            "(too large to show, {size} bytes. Read some of its {} items, such as `/0`)",
            items.len()
        ),
        Value::String(_) => format!("(too large to show, {size} bytes. Read it alone)"),
        _ => format!("(too large to show, {size} bytes. Look into the file)"),
    }
}

fn list_documents(documents: &[Path]) -> String {
    let mut text = format!("{} documents\n", documents.len());
    for (i, document) in documents.iter().enumerate() {
        if text.len() > REPLY {
            let left = documents.len() - i;
            let _ = writeln!(text, "and {left} more. Use a narrower pattern");
            break;
        }
        let _ = writeln!(text, "  {}", quote_path(document));
    }
    text
}

fn brief(brief: &Brief, told: &mut Vec<Sequence>) -> String {
    let mut text = line(&format!("your goal: {}", quote(&brief.goal)));
    let _ = writeln!(text, "revision {}", brief.revision.0);
    let tasks = brief.tasks.iter().map(show::describe_task);
    let claims = brief.claims.iter().map(show::describe_claim);
    let entries = |entries: &[Entry]| entries.iter().map(entry_line).collect::<Vec<_>>();
    let indent = |text: String| format!("  {text}");
    list(
        &mut text,
        "open tasks",
        &tasks.map(indent).collect::<Vec<_>>(),
        "All are in `.kepler/tasks`",
    );
    list(
        &mut text,
        "claims",
        &claims.map(indent).collect::<Vec<_>>(),
        "An edit still respects them",
    );
    list(
        &mut text,
        "decisions",
        &entries(&brief.decisions),
        "All are in `.kepler/decisions`",
    );
    let first = list(
        &mut text,
        "since your last call",
        &entries(&brief.news),
        "What concerns you also comes as news",
    );
    told.extend(brief.news[first..].iter().map(|entry| entry.sequence));
    text
}

/// Adds the newest lines, in their order. Gives the number of older ones that it left out.
fn list(text: &mut String, title: &str, lines: &[String], rest: &str) -> usize {
    if lines.is_empty() {
        return 0;
    }
    let lines: Vec<_> = lines.iter().map(|text| line(text)).collect();
    let mut room = LIST;
    let fits = lines.iter().rev().take_while(|line| {
        let left = room.checked_sub(line.len());
        room = left.unwrap_or(0);
        left.is_some()
    });
    let first = lines.len() - fits.count();
    let _ = writeln!(text, "{title}:");
    if first > 0 {
        let _ = writeln!(text, "  ({first} older ones left out. {rest})");
    }
    text.extend(lines[first..].iter().map(String::as_str));
    first
}

/// As many entries as fit, and how many these are.
pub fn news(entries: &[Entry]) -> (String, usize) {
    let mut text = String::new();
    for (i, entry) in entries.iter().enumerate() {
        let line = entry_line(entry);
        if i > 0 && text.len() + line.len() > NEWS {
            return (text, i);
        }
        text += &line;
    }
    (text, entries.len())
}

/// Puts a result together. Ours comes first, so nothing in the data can come before the mark.
pub fn result(reply: &str, news: &str, more: bool) -> String {
    let mut text = String::new();
    if reply.contains('"') || !news.is_empty() {
        text = format!("{}\n", show::MARK_TEXT);
    }
    text += reply;
    if !news.is_empty() {
        let _ = write!(text, "news for you:\n{news}");
    }
    if more {
        text += "There is more news. Call `wait` for it.\n";
    }
    harmless(Format::Text, text.trim_end())
}

#[cfg(test)]
mod tests {
    use kepler_protocol::{Revision, hub::Read};
    use serde_json::json;

    use super::*;

    fn values(values: Vec<Value>) -> Reply {
        let read = |value| Read {
            path: Path::parse("a.json").unwrap(),
            value: Some(value),
        };
        Reply::Values {
            revision: Revision(3),
            values: values.into_iter().map(read).collect(),
        }
    }

    fn reply_to(reply: &Reply) -> (String, Vec<Sequence>) {
        super::reply(reply, None, 0)
    }

    #[test]
    fn large_values_become_an_outline() {
        let large = "x".repeat(REPLY);
        let (text, _) = reply_to(&values(vec![
            json!({ "small": 1 }),
            json!({ "a/b": large, "c": 1 }),
            json!([large]),
            json!(2),
        ]));
        assert!(text.contains(r#"{"small":1}"#), "{text}");
        assert!(
            text.contains(r#"Read fewer of its keys: "a~1b" "c")"#),
            "{text}"
        );
        assert!(text.contains("its 1 items"), "{text}");
        assert!(text.ends_with("= 2\n"), "{text}");
    }

    #[test]
    fn no_reply_fills_the_context() {
        let many: serde_json::Map<_, _> = (0..5_000).map(|i| (format!("k{i}"), json!(i))).collect();
        let (text, _) = reply_to(&values(vec![Value::Object(many); 256]));
        assert!(text.len() < 32 << 10, "{}", text.len());
        let names = (0..10_000).map(|i| Path::parse(&format!("a/{i}.json")).unwrap());
        let text = list_documents(&names.collect::<Vec<_>>());
        assert!(
            text.len() < 32 << 10 && text.contains("more. Use"),
            "{text}"
        );
    }

    #[test]
    fn a_long_string_comes_in_parts() {
        let line = "é \"a\" line\n";
        let long = line.repeat(4 * REPLY / line.len());
        let mut found = String::new();
        let mut from = 0;
        loop {
            let (text, _) = super::reply(&values(vec![json!(long)]), None, from);
            assert!(text.len() <= REPLY, "{}", text.len());
            let shown = text.split_once(" = ").unwrap().1;
            let (part, note) = shown.rsplit_once(" (bytes ").unwrap();
            found += serde_json::from_str::<String>(part).unwrap().as_str();
            assert!(note.starts_with(&format!("{from} to ")), "{note}");
            match note.split_once("with `from` ") {
                Some((_, rest)) => from = rest.trim_end_matches(")\n").parse().unwrap(),
                None => break assert!(note.ends_with("the end)\n"), "{note}"),
            }
        }
        assert_eq!(found, long);
        // A start inside a character moves back to it.
        let (text, _) = super::reply(&values(vec![json!("aé")]), None, 2);
        assert!(
            text.contains(r#"= "é" (bytes 1 to 3 of 3, the end)"#),
            "{text}"
        );
    }

    /// Reads `long` part by part, and checks that each part moves on.
    fn read_in_parts(long: &str) -> String {
        let mut found = String::new();
        let mut from = 0;
        loop {
            let (text, _) = super::reply(&values(vec![json!(long)]), None, from);
            let shown = text.split_once(" = ").unwrap().1;
            let (part, note) = shown.rsplit_once(" (bytes ").unwrap();
            let part = serde_json::from_str::<String>(part).unwrap();
            assert!(!part.is_empty(), "{note}");
            found += &part;
            match note.split_once("with `from` ") {
                Some((_, rest)) => {
                    let next = rest.trim_end_matches(")\n").parse().unwrap();
                    assert!(next > from, "{note}");
                    from = next;
                }
                None => break,
            }
        }
        found
    }

    #[test]
    fn escapes_do_not_stop_the_parts() {
        let control: String = (0..32u8).map(char::from).collect();
        for long in [
            "\n".repeat(3 * REPLY),
            "\\".repeat(3 * REPLY),
            control.repeat(REPLY / 8),
            "é\u{1}\"".repeat(REPLY),
        ] {
            assert_eq!(read_in_parts(&long), long);
        }
    }

    #[test]
    fn a_cut_does_not_split_a_character() {
        assert!(cut("éé".into(), 3).starts_with("é ..."));
    }
}
