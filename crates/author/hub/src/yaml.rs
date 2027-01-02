//! Reads YAML as the values that JSON has, and changes a few of them in a text without touching the
//! rest of it.
//!
//! **What an agent sees.** A file with one YAML document is that document. A file with several, with
//! `---` between them, is an array of them: `controllers.yaml#/1/name` is in the second one. Scalars
//! mean what YAML 1.2 says. Aliases, anchors and tags are refused, because an edit behind an alias
//! would change several places at once.
//!
//! **How it writes.** It compares the values of the old text with the new ones, and replaces only the
//! lines that differ. So comments, order and blank lines stay, also in JSON, whose texts it can edit
//! too. A removed entry takes the comment on its own line with it, and leaves those above it. Whoever
//! calls [`edit`] reads the result again, and writes everything anew if it isn't what it should be.

use std::{collections::BTreeSet, ops::Range};

use saphyr_parser::{Event, Marker, Parser, ScalarStyle};
use serde_json::{Map, Number, Value};

use crate::data::MAX_BYTES;

/// Lower than the limit of `serde_json`, because replies hold these values deeper inside.
const MAX_DEPTH: usize = 100;

/// A value, and where it is in the text.
struct Node {
    /// In bytes. An empty value is where one would go.
    at: Range<usize>,
    is: Is,
}

enum Is {
    Scalar(Value),
    List { flow: bool, items: Vec<Item> },
    Map { flow: bool, entries: Vec<Entry> },
}

struct Item {
    /// Where its `-` is, if that is easy to find.
    dash: Option<usize>,
    node: Node,
}

struct Entry {
    key: String,
    /// Where the key starts.
    start: usize,
    node: Node,
    /// The place after the `:`.
    colon: usize,
}

impl Entry {
    fn end(&self) -> usize {
        self.node.at.end.max(self.colon)
    }
}

pub(crate) struct Yaml {
    /// Each document, and where its `---` is or would be.
    documents: Vec<(usize, Node)>,
}

impl Node {
    fn value(&self) -> Value {
        match &self.is {
            Is::Scalar(value) => value.clone(),
            Is::List { items, .. } => items.iter().map(|item| item.node.value()).collect(),
            Is::Map { entries, .. } => {
                let entries = entries.iter().map(|e| (e.key.clone(), e.node.value()));
                Value::Object(entries.collect())
            }
        }
    }

    fn is(&self, value: &Value) -> bool {
        match (&self.is, value) {
            (Is::Scalar(known), _) => known == value,
            (Is::List { items, .. }, Value::Array(new)) => {
                items.len() == new.len() && items.iter().zip(new).all(|(old, new)| old.node.is(new))
            }
            (Is::Map { entries, .. }, Value::Object(new)) => {
                let same = |e: &Entry| new.get(&e.key).is_some_and(|new| e.node.is(new));
                entries.len() == new.len() && entries.iter().all(same)
            }
            _ => false,
        }
    }
}

impl Yaml {
    pub fn value(&self) -> Value {
        match &self.documents[..] {
            [(_, one)] => one.value(),
            several => several.iter().map(|(_, node)| node.value()).collect(),
        }
    }

    pub fn has_several(&self) -> bool {
        self.documents.len() > 1
    }
}

/// The error says what is wrong, without a quote from the text.
pub(crate) fn read(text: &str) -> Result<Yaml, String> {
    let mut reader = Reader {
        text,
        // The library counts characters.
        places: text.char_indices().map(|(at, _)| at).collect(),
        open: vec![],
    };
    let mut documents = Vec::new();
    let mut start = 0;
    for event in Parser::new_from_str(text) {
        let (event, span) =
            event.map_err(|e| format!("it isn't valid YAML at {}", place(e.marker())))?;
        match event {
            Event::DocumentStart(_) => start = reader.byte(&span.start),
            // Such as after a last `---`.
            Event::Scalar(text, ScalarStyle::Plain, 0, None)
                if text.is_empty() && reader.open.is_empty() => {}
            event => {
                let range = reader.byte(&span.start)..reader.byte(&span.end);
                let done = reader
                    .take(event, range)
                    .map_err(|why| format!("{why} at {}", place(&span.start)))?;
                documents.extend(done.map(|node| (start, node)));
            }
        }
    }
    if documents.is_empty() {
        return Err("it holds no document".into());
    }
    Ok(Yaml { documents })
}

fn place(marker: &Marker) -> String {
    format!("line {} column {}", marker.line(), marker.col() + 1)
}

/// A list or a map that isn't complete yet.
struct Open {
    node: Node,
    keys: BTreeSet<String>,
    /// The key whose value comes next, where it starts, and the place after its `:`.
    key: Option<(String, usize, usize)>,
}

struct Reader<'a> {
    text: &'a str,
    places: Vec<usize>,
    open: Vec<Open>,
}

impl Reader<'_> {
    fn byte(&self, marker: &Marker) -> usize {
        let at = self.places.get(marker.index());
        at.copied().unwrap_or(self.text.len())
    }

    /// Returns the document that this completes.
    fn take(&mut self, event: Event, at: Range<usize>) -> Result<Option<Node>, String> {
        const NOT_YET: &str = "the hub can't read anchors, aliases and tags yet: there is one";
        let mut node = match event {
            Event::Alias(_) => return Err(NOT_YET.into()),
            Event::Scalar(_, _, anchor, ref tag)
            | Event::SequenceStart(anchor, ref tag)
            | Event::MappingStart(anchor, ref tag)
                if anchor != 0 || tag.is_some() =>
            {
                return Err(NOT_YET.into());
            }
            Event::SequenceStart(..) | Event::MappingStart(..) => {
                if self.open.len() == MAX_DEPTH {
                    return Err("it is nested too deep".into());
                }
                let flow = self.text[at.start..].starts_with(['{', '['])
                    || self.open.last().is_some_and(|open| match open.node.is {
                        Is::List { flow, .. } | Is::Map { flow, .. } => flow,
                        Is::Scalar(_) => false,
                    });
                let is = if matches!(event, Event::MappingStart(..)) {
                    let entries = vec![];
                    Is::Map { flow, entries }
                } else {
                    let items = vec![];
                    Is::List { flow, items }
                };
                self.open.push(Open {
                    node: Node { at, is },
                    keys: BTreeSet::new(),
                    key: None,
                });
                return Ok(None);
            }
            Event::SequenceEnd | Event::MappingEnd => {
                let Some(Open { mut node, .. }) = self.open.pop() else {
                    return Ok(None);
                };
                match &node.is {
                    Is::List { flow: true, .. } | Is::Map { flow: true, .. } => {
                        node.at.end = at.end;
                    }
                    Is::List { items, .. } => {
                        node.at.end = items.last().map_or(at.end, |item| item.node.at.end);
                    }
                    Is::Map { entries, .. } => {
                        if let (Some(first), Some(last)) = (entries.first(), entries.last()) {
                            node.at = first.start..last.end();
                        }
                    }
                    Is::Scalar(_) => {}
                }
                node
            }
            Event::Scalar(text, style, ..) => {
                let value = if style == ScalarStyle::Plain {
                    plain(&text)?
                } else {
                    Value::String(text.into_owned())
                };
                // Blank lines after a text with `|` aren't lines of the next entry.
                let end = at.start + self.text[at.clone()].trim_end().len();
                Node {
                    at: at.start..end,
                    is: Is::Scalar(value),
                }
            }
            _ => return Ok(None),
        };
        let Some(open) = self.open.last_mut() else {
            return Ok(Some(node));
        };
        match (&mut open.node.is, open.key.take()) {
            (Is::Map { entries, .. }, Some((key, start, colon))) => {
                if node.at.is_empty() {
                    node.at = colon..colon;
                }
                entries.push(Entry {
                    key,
                    start,
                    node,
                    colon,
                });
            }
            (Is::Map { .. }, None) => {
                let Is::Scalar(Value::String(key)) = node.is else {
                    return Err("a key must be text. Put it in quotes".into());
                };
                if !open.keys.insert(key.clone()) {
                    return Err("a key comes twice in one map".into());
                }
                let rest = &self.text[node.at.end..];
                let colon = rest.trim_start().strip_prefix(':');
                let colon = colon.ok_or("the hub can't read keys with `?`, or without a `:`")?;
                let colon = self.text.len() - colon.len();
                open.key = Some((key, node.at.start, colon));
            }
            (Is::List { flow, items }, _) => {
                let before = self.text[..node.at.start].trim_end();
                let dash = before.ends_with('-').then(|| before.len() - 1);
                let dash = dash.filter(|_| !*flow);
                if let (true, Some(dash)) = (node.at.is_empty(), dash) {
                    node.at = dash + 1..dash + 1;
                }
                items.push(Item { dash, node });
            }
            (Is::Scalar(_), _) => {}
        }
        Ok(None)
    }
}

/// What a scalar without quotes means in the core schema of YAML 1.2.
fn plain(text: &str) -> Result<Value, &'static str> {
    const NO_NUMBER: &str = "JSON has no such number";
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        ".nan" | ".NaN" | ".NAN" => return Err(NO_NUMBER),
        _ => {}
    }
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    if matches!(body, ".inf" | ".Inf" | ".INF") {
        return Err(NO_NUMBER);
    }
    for (start, base) in [("0x", 16), ("0o", 8)] {
        let digits = text.strip_prefix(start);
        if let Some(digits) = digits.filter(|d| all(d, |c| c.is_digit(base))) {
            let number = u64::from_str_radix(digits, base).map_err(|_| "a number is too large")?;
            return Ok(number.into());
        }
    }
    if all(body, |c| c.is_ascii_digit()) && text != "-0" {
        if let Ok(number) = text.parse::<i64>() {
            return Ok(number.into());
        }
        if let Ok(number) = text.parse::<u64>() {
            return Ok(number.into());
        }
    }
    let (mantissa, exponent) = body.split_once(['e', 'E']).unwrap_or((body, "0"));
    let (whole, part) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    let digits = |text: &str| text.bytes().all(|b| b.is_ascii_digit());
    let is_number = digits(whole)
        && digits(part)
        && !(whole.is_empty() && part.is_empty())
        && all(exponent, |c| c.is_ascii_digit());
    if !is_number {
        return Ok(text.into());
    }
    let number = text.parse().ok().and_then(Number::from_f64);
    number.map(Value::Number).ok_or("a number is too large")
}

fn all(text: &str, is_it: impl Fn(char) -> bool) -> bool {
    !text.is_empty() && text.chars().all(is_it)
}

/// Words that some readers take for `true`, `false` or `null`.
fn is_word(text: &str) -> bool {
    let words = [
        "true", "false", "null", "yes", "no", "on", "off", "y", "n", "~",
    ];
    words.iter().any(|word| word.eq_ignore_ascii_case(text))
}

/// Which language the new parts are in.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Style {
    Yaml,
    Json,
}

/// A text in which only those values differ that `new` changes. `None` if that isn't easy.
pub(crate) fn edit(text: &str, new: &Value, style: Style) -> Option<String> {
    let mut text = text.to_owned();
    let line_end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if style == Style::Yaml && !text.ends_with('\n') {
        text += line_end;
    }
    let yaml = read(&text).ok()?;
    let mut editor = Editor {
        text: &text,
        writer: Writer::new(style),
        edits: vec![],
    };
    match &yaml.documents[..] {
        [(_, one)] => editor.change(one, new, &Place::Root),
        several => editor.change_documents(several, new.as_array()?)?,
    }
    let Editor {
        writer, mut edits, ..
    } = editor;
    if writer.is_full {
        return None;
    }
    // Where several start at one place, they stay in the order in which they came.
    edits.sort_by_key(|(at, _)| (at.start, at.end));
    let (mut out, mut done) = (String::new(), 0);
    for (at, new) in edits {
        out += text.get(done..at.start)?;
        out += &new.replace('\n', line_end);
        done = at.end;
    }
    out += &text[done..];
    Some(out)
}

/// A text for values that have none yet. `None` if it would be too large.
pub(crate) fn write(value: &Value) -> Option<String> {
    let mut writer = Writer::new(Style::Yaml);
    let mut text = writer.show(|w| w.block(value, 0));
    text.push('\n');
    (!writer.is_full).then_some(text)
}

/// The same with the comments at the top of an old text, for one or several documents.
pub(crate) fn write_again(old: &str, value: &Value) -> Option<String> {
    let yaml = read(old).ok()?;
    let head = &old[..yaml.documents.first()?.1.at.start];
    let documents = match value {
        Value::Array(several) if yaml.has_several() => several.iter().map(write).collect(),
        one => write(one).map(|text| vec![text]),
    };
    Some(format!("{head}{}", documents?.join("---\n")))
}

/// What is around a value.
enum Place {
    /// It is the whole document.
    Root,
    /// It comes after a `:` in a map whose keys have this column.
    Entry { colon: usize, column: usize },
    /// It comes after a `-` in this column.
    Item { dash: usize },
    /// It is inside of `{}` or `[]`.
    Flow,
}

struct Editor<'a> {
    text: &'a str,
    writer: Writer,
    edits: Vec<(Range<usize>, String)>,
}

impl Editor<'_> {
    fn line_start(&self, at: usize) -> usize {
        self.text[..at].rfind('\n').map_or(0, |end| end + 1)
    }

    fn next_line(&self, at: usize) -> usize {
        let end = self.text[at..].find('\n');
        end.map_or(self.text.len(), |end| at + end + 1)
    }

    fn column(&self, at: usize) -> usize {
        self.text[self.line_start(at)..at].chars().count()
    }

    fn is_first_in_line(&self, at: usize) -> bool {
        self.text[self.line_start(at)..at].trim().is_empty()
    }

    fn change(&mut self, node: &Node, new: &Value, place: &Place) {
        let before = self.edits.len();
        let done = match (&node.is, new) {
            (Is::Scalar(old), new) if old == new => Some(()),
            (Is::Map { flow, entries }, Value::Object(new)) => self.change_map(*flow, entries, new),
            (Is::List { flow, items }, Value::Array(new)) => self.change_list(*flow, items, new),
            _ => None,
        };
        if done.is_none() {
            self.edits.truncate(before);
            self.replace(node, new, place);
        }
    }

    fn replace(&mut self, node: &Node, new: &Value, place: &Place) {
        let is_block = matches!(
            &node.is,
            Is::List { flow: false, .. } | Is::Map { flow: false, .. }
        );
        let space = if node.at.is_empty() { " " } else { "" };
        let edit = match place {
            Place::Entry { colon, column } if is_block || self.writer.is_block(new) => {
                let text = self.writer.show(|w| w.after_key(new, *column));
                (*colon..node.at.end, text)
            }
            Place::Root | Place::Item { .. } => {
                let column = match place {
                    Place::Item { dash } => self.column(*dash) + 2,
                    _ => 0,
                };
                let text = self.writer.show(|w| {
                    w.push(space);
                    w.block(new, column);
                });
                (node.at.clone(), text)
            }
            Place::Entry { .. } | Place::Flow => {
                let text = self.writer.show(|w| {
                    w.push(space);
                    w.flow(new);
                });
                (node.at.clone(), text)
            }
        };
        self.edits.push(edit);
    }

    /// `None` if the whole map has to be written again.
    fn change_map(
        &mut self,
        flow: bool,
        entries: &[Entry],
        new: &Map<String, Value>,
    ) -> Option<()> {
        let is_kept = |entry: &Entry| new.contains_key(&entry.key);
        let first_kept = entries.iter().position(is_kept)?;
        let (first, last) = (entries.first()?, entries.last()?);
        let column = self.column(first.start);
        for entry in entries {
            if let Some(new) = new.get(&entry.key) {
                let place = if flow {
                    Place::Flow
                } else {
                    let colon = entry.colon;
                    Place::Entry { colon, column }
                };
                self.change(&entry.node, new, &place);
            }
        }
        let is_known = |key: &str| entries.iter().any(|entry| entry.key == key);
        let added: Vec<_> = new.iter().filter(|(key, _)| !is_known(key)).collect();
        if flow {
            let spans: Vec<_> = entries.iter().map(|e| e.start..e.end()).collect();
            self.remove_from_flow(&spans, |i| is_kept(&entries[i]));
            let added = added.into_iter().map(|(key, value)| {
                self.writer.show(|w| {
                    w.key(key);
                    w.push(": ");
                    w.flow(value);
                })
            });
            let added = added.collect();
            self.add_to_flow(&spans, |i| is_kept(&entries[i]), added);
            return Some(());
        }
        // The first one can share its line with the `-` of a list.
        let mut gone = entries;
        if first_kept > 0 && !self.is_first_in_line(first.start) {
            let to = entries[first_kept].start;
            self.edits.push((first.start..to, String::new()));
            gone = &entries[first_kept..];
        }
        for entry in gone.iter().filter(|entry| !is_kept(entry)) {
            self.remove_lines(entry.start, entry.end());
        }
        let at = self.next_line(last.end());
        for (key, value) in added {
            let text = self.writer.show(|w| {
                w.pad(column);
                w.key(key);
                w.push(":");
                w.after_key(value, column);
                w.push("\n");
            });
            self.edits.push((at..at, text));
        }
        Some(())
    }

    /// `None` if the whole list has to be written again.
    fn change_list(&mut self, flow: bool, items: &[Item], new: &[Value]) -> Option<()> {
        let is_same = |(old, new): &(&Item, &Value)| old.node.is(new);
        let start = items.iter().zip(new).take_while(is_same).count();
        let (old_rest, new_rest) = (&items[start..], &new[start..]);
        let both = old_rest.iter().rev().zip(new_rest.iter().rev());
        let end = both.take_while(is_same).count();
        let old_rest = &old_rest[..old_rest.len() - end];
        let new_rest = &new_rest[..new_rest.len() - end];
        if old_rest.is_empty() && new_rest.is_empty() {
            return Some(());
        }
        if items.is_empty() || new.is_empty() {
            return None;
        }
        // Those that take the place of others, and then what is left on one side.
        for (old, new) in old_rest.iter().zip(new_rest) {
            let place = if flow {
                Place::Flow
            } else {
                Place::Item { dash: old.dash? }
            };
            self.change(&old.node, new, &place);
        }
        let paired = old_rest.len().min(new_rest.len());
        let gone = start + paired..start + old_rest.len();
        let added = &new_rest[paired..];
        let next = start + paired;
        if flow {
            let spans: Vec<_> = items.iter().map(|item| item.node.at.clone()).collect();
            self.remove_from_flow(&spans, |i| !gone.contains(&i));
            let added = added.iter().map(|new| self.writer.show(|w| w.flow(new)));
            let added: Vec<_> = added.collect();
            if let Some(span) = spans.get(next).filter(|_| !added.is_empty()) {
                let text = added.join(", ") + ", ";
                self.edits.push((span.start..span.start, text));
            } else {
                self.add_to_flow(&spans, |i| !gone.contains(&i), added);
            }
            return Some(());
        }
        for item in &items[gone] {
            if !self.is_first_in_line(item.dash?) {
                return None;
            }
            self.remove_lines(item.dash?, item.node.at.end);
        }
        let first = items[0].dash?;
        let column = self.column(first);
        let at = match next.checked_sub(1) {
            Some(before) => self.next_line(items[before].node.at.end),
            None if self.is_first_in_line(first) => self.line_start(first),
            None => return None,
        };
        for new in added {
            let text = self.writer.show(|w| {
                w.pad(column);
                w.push("- ");
                w.block(new, column + 2);
                w.push("\n");
            });
            self.edits.push((at..at, text));
        }
        Some(())
    }

    fn remove_lines(&mut self, start: usize, end: usize) {
        let lines = self.line_start(start)..self.next_line(end);
        self.edits.push((lines, String::new()));
    }

    /// Each one goes with the comma after it, and the last ones with the comma before them. One stays.
    fn remove_from_flow(&mut self, spans: &[Range<usize>], is_kept: impl Fn(usize) -> bool) {
        let last = (0..spans.len()).rev().find(|i| is_kept(*i)).unwrap_or(0);
        for i in (0..last).filter(|i| !is_kept(*i)) {
            let at = spans[i].start..spans[i + 1].start;
            self.edits.push((at, String::new()));
        }
        if last + 1 < spans.len() {
            let at = spans[last].end..spans[spans.len() - 1].end;
            self.edits.push((at, String::new()));
        }
    }

    /// Adds to the end, on lines of their own if the last one has one.
    fn add_to_flow(
        &mut self,
        spans: &[Range<usize>],
        is_kept: impl Fn(usize) -> bool,
        added: Vec<String>,
    ) {
        let Some(last) = (0..spans.len()).rev().find(|i| is_kept(*i)) else {
            return;
        };
        let Range { start, end } = spans[last];
        let line = self.line_start(start);
        let between = if self.is_first_in_line(start) && line > 0 {
            format!(",\n{}", &self.text[line..start])
        } else {
            ", ".into()
        };
        for new in added {
            self.edits.push((end..end, format!("{between}{new}")));
        }
    }

    fn change_documents(&mut self, documents: &[(usize, Node)], new: &[Value]) -> Option<()> {
        let is_same = |((_, old), new): &(&(usize, Node), &Value)| old.is(new);
        let start = documents.iter().zip(new).take_while(is_same).count();
        let (old_rest, new_rest) = (&documents[start..], &new[start..]);
        let both = old_rest.iter().rev().zip(new_rest.iter().rev());
        let end = both.take_while(is_same).count();
        let old_rest = &old_rest[..old_rest.len() - end];
        let new_rest = &new_rest[..new_rest.len() - end];
        for ((_, old), new) in old_rest.iter().zip(new_rest) {
            self.change(old, new, &Place::Root);
        }
        let paired = old_rest.len().min(new_rest.len());
        let next = start + paired;
        let start_of = |i: usize| documents.get(i).map_or(self.text.len(), |(at, _)| *at);
        let to = start_of(start + old_rest.len());
        if old_rest.len() > paired {
            let at = if next > 0 {
                start_of(next)..to
            } else {
                // The first one can be there without a `---`. The next one that stays gives it its own.
                let first = self.line_start(documents[0].1.at.start);
                first..self.next_line(to)
            };
            self.edits.push((at, String::new()));
        }
        for new in &new_rest[paired..] {
            let document = write(new)?;
            let (at, text) = if next > 0 {
                (start_of(next), format!("---\n{document}"))
            } else {
                let first = self.line_start(documents[0].1.at.start);
                (first, format!("{document}---\n"))
            };
            self.edits.push((at..at, text));
        }
        Some(())
    }
}

/// Writes values. Once it wrote too much, it writes nothing more: deep values have long lines.
struct Writer {
    style: Style,
    out: String,
    room: usize,
    is_full: bool,
}

impl Writer {
    fn new(style: Style) -> Self {
        Self {
            style,
            out: String::new(),
            room: MAX_BYTES,
            is_full: false,
        }
    }

    fn show(&mut self, write: impl FnOnce(&mut Self)) -> String {
        write(self);
        std::mem::take(&mut self.out)
    }

    fn push(&mut self, text: &str) {
        match self.room.checked_sub(text.len()) {
            Some(room) if !self.is_full => {
                self.room = room;
                self.out += text;
            }
            _ => self.is_full = true,
        }
    }

    fn pad(&mut self, column: usize) {
        self.push(&" ".repeat(column));
    }

    /// Whether a value gets lines of its own. Vectors stay on one.
    fn is_block(&self, value: &Value) -> bool {
        self.style == Style::Yaml
            && match value {
                Value::Array(items) => !items.iter().all(Value::is_number),
                Value::Object(map) => !map.is_empty(),
                _ => false,
            }
    }

    /// Starts in the middle of a line. The next lines start at `column`.
    fn block(&mut self, value: &Value, column: usize) {
        match value {
            _ if !self.is_block(value) => self.flow(value),
            Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        self.push("\n");
                        self.pad(column);
                    }
                    self.push("- ");
                    self.block(item, column + 2);
                }
            }
            Value::Object(map) => {
                for (i, (key, value)) in map.iter().enumerate() {
                    if i > 0 {
                        self.push("\n");
                        self.pad(column);
                    }
                    self.key(key);
                    self.push(":");
                    self.after_key(value, column);
                }
            }
            _ => {}
        }
    }

    /// The value of a key in this column.
    fn after_key(&mut self, value: &Value, column: usize) {
        if self.is_block(value) {
            self.push("\n");
            self.pad(column + 2);
            self.block(value, column + 2);
        } else {
            self.push(" ");
            self.flow(value);
        }
    }

    fn flow(&mut self, value: &Value) {
        match value {
            Value::Array(items) => {
                self.push("[");
                for (i, item) in items.iter().enumerate() {
                    self.push(if i > 0 { ", " } else { "" });
                    self.flow(item);
                }
                self.push("]");
            }
            Value::Object(map) if map.is_empty() => self.push("{}"),
            Value::Object(map) => {
                for (i, (key, value)) in map.iter().enumerate() {
                    self.push(if i > 0 { ", " } else { "{ " });
                    self.key(key);
                    self.push(": ");
                    self.flow(value);
                }
                self.push(" }");
            }
            Value::String(text) => self.key(text),
            Value::Number(number) if self.style == Style::Yaml => {
                let text = number.to_string();
                // YAML 1.1 only knows `1.0e+30`.
                let text = match text.split_once('e') {
                    Some((mantissa, exponent)) => {
                        let part = if mantissa.contains('.') { "" } else { ".0" };
                        let sign = if exponent.starts_with('-') { "" } else { "+" };
                        format!(
                            "{mantissa}{part}e{sign}{}",
                            exponent.trim_start_matches('+')
                        )
                    }
                    None => text,
                };
                self.push(&text);
            }
            other => self.push(&other.to_string()),
        }
    }

    /// Writes a key or another text, in quotes if anybody could read it as something else.
    fn key(&mut self, text: &str) {
        let is_plain = |c: char| c.is_ascii_alphanumeric() || "$_-./()' :".contains(c);
        let is_simple = self.style == Style::Yaml
            && text.starts_with(|c: char| c.is_ascii_alphabetic() || c == '$' || c == '_')
            && text.chars().all(is_plain)
            && !text.contains(": ")
            && !text.ends_with([' ', ':'])
            && !is_word(text);
        if is_simple {
            self.push(text);
        } else {
            // YAML reads the quotes of JSON.
            self.push(&Value::from(text).to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

    use serde_json::json;

    use super::*;

    const SCENE: &str = "\
# The scene
name: Field  # its name

placements:
  # The walker
  - controller: Walker
    position: [0, 0, 0]
    tags:
      - A
      - B
  # The stone
  - controller: Stone
    overrides: { Size: 60, Weight: 5 } # weak
empty:
last: |
  two
  lines
";

    fn value(text: &str) -> Value {
        read(text).unwrap_or_else(|e| panic!("{e}\n{text}")).value()
    }

    /// Changes a value, and checks that exactly this comes out, without writing everything anew.
    #[track_caller]
    fn check(text: &str, change: impl FnOnce(&mut Value), expected: &str) {
        let mut new = value(text);
        change(&mut new);
        let out = edit(text, &new, Style::Yaml).unwrap();
        assert_eq!(out, expected);
        assert_eq!(value(&out), new);
    }

    #[track_caller]
    fn check_scene(change: impl FnOnce(&mut Value), old: &str, new: &str) {
        assert_eq!(SCENE.matches(old).count(), 1);
        check(SCENE, change, &SCENE.replace(old, new));
    }

    #[test]
    fn a_text_is_the_value_that_json_would_have() {
        let scene = json!({
            "name": "Field",
            "placements": [
                { "controller": "Walker", "position": [0, 0, 0], "tags": ["A", "B"] },
                { "controller": "Stone", "overrides": { "Size": 60, "Weight": 5 } },
            ],
            "empty": null,
            "last": "two\nlines\n",
        });
        assert_eq!(value(SCENE), scene);
        let scalars = "[1, -2, 1.0, 0x1F, 0o17, .5, 1., 1e3, '1', \"a\\n\", yes, ~, True, -0]";
        let read = json!([
            1, -2, 1.0, 31, 15, 0.5, 1.0, 1000.0, "1", "a\n", "yes", null, true, -0.0
        ]);
        assert_eq!(value(scalars), read);
    }

    #[test]
    fn a_change_keeps_the_rest_of_the_text() {
        check_scene(|v| v["name"] = json!("Yard"), "Field  #", "Yard  #");
        check_scene(
            |v| v["placements"][1]["overrides"]["Size"] = json!(70.5),
            "60",
            "70.5",
        );
        check_scene(
            |v| v["placements"][0]["position"][2] = json!(-1),
            "0, 0]",
            "0, -1]",
        );
        check_scene(|v| v["empty"] = json!("now"), "empty:", "empty: now");
        check_scene(|v| v["last"] = json!("no"), "|\n  two\n  lines", "\"no\"");
        check_scene(
            |v| v["empty"] = json!({ "a": [{ "b": 1, "c": [] }], "d": [1, 2] }),
            "empty:",
            "empty:\n  a:\n    - b: 1\n      c: []\n  d: [1, 2]",
        );
        check_scene(
            |v| v["placements"][0]["tags"] = json!("none"),
            "tags:\n      - A\n      - B",
            "tags: none",
        );
    }

    #[test]
    fn entries_come_and_go_with_their_lines() {
        let map = |v: &mut Value, change: fn(&mut Map<String, Value>)| {
            change(v.as_object_mut().unwrap());
        };
        check_scene(
            |v| map(v, |m| drop(m.insert("new".into(), json!({ "a": 1 })))),
            "  lines\n",
            "  lines\nnew:\n  a: 1\n",
        );
        check_scene(
            |v| map(v, |m| drop(m.remove("name"))),
            "name: Field  # its name\n",
            "",
        );
        // The first key shares its line with the `-`.
        check_scene(
            |v| map(&mut v["placements"][0], |m| drop(m.remove("controller"))),
            "controller: Walker\n    ",
            "",
        );
        check_scene(
            |v| {
                map(&mut v["placements"][1]["overrides"], |m| {
                    drop(m.remove("Weight"))
                })
            },
            ", Weight: 5",
            "",
        );
        check_scene(
            |v| {
                map(&mut v["placements"][1]["overrides"], |m| {
                    drop(m.insert("X".into(), json!(1)))
                })
            },
            "Weight: 5",
            "Weight: 5, X: 1",
        );
        let list = |v: &mut Value, change: fn(&mut Vec<Value>)| {
            change(v.as_array_mut().unwrap());
        };
        check_scene(
            |v| {
                list(&mut v["placements"], |l| {
                    l.push(json!({ "a": 1, "b": "x: y" }))
                })
            },
            "# weak\n",
            "# weak\n  - a: 1\n    b: \"x: y\"\n",
        );
        check_scene(
            |v| list(&mut v["placements"], |l| l.insert(0, json!("first"))),
            "  - controller: Walker",
            "  - first\n  - controller: Walker",
        );
        check_scene(
            |v| list(&mut v["placements"][0]["tags"], |l| drop(l.remove(0))),
            "      - A\n",
            "",
        );
        check_scene(
            |v| {
                list(&mut v["placements"][0]["position"], |l| {
                    l.insert(1, json!(7))
                })
            },
            "[0, 0, 0]",
            "[0, 0, 0, 7]".replace("0, 0, 0, 7", "0, 7, 0, 0").as_str(),
        );
        check_scene(
            |v| list(&mut v["placements"][0]["tags"], Vec::clear),
            "tags:\n      - A\n      - B",
            "tags: []",
        );
    }

    #[test]
    fn several_documents_are_an_array() {
        let text = "# all\na: 1 # one\n---\n# two\na: 2\n---\na: 3\n";
        assert_eq!(value(text), json!([{ "a": 1 }, { "a": 2 }, { "a": 3 }]));
        let list =
            |change: fn(&mut Vec<Value>)| move |v: &mut Value| change(v.as_array_mut().unwrap());
        check(
            text,
            |v| v[1]["a"] = json!(5),
            &text.replace("a: 2", "a: 5"),
        );
        check(
            text,
            list(|l| drop(l.remove(1))),
            "# all\na: 1 # one\n---\na: 3\n",
        );
        check(
            text,
            list(|l| drop(l.remove(0))),
            "# all\n# two\na: 2\n---\na: 3\n",
        );
        check(
            text,
            list(|l| l.push(json!({ "b": 4 }))),
            &format!("{text}---\nb: 4\n"),
        );
        check(
            text,
            list(|l| l.insert(0, json!({ "b": 4 }))),
            &text.replace("a: 1", "b: 4\n---\na: 1"),
        );
        check(
            text,
            list(|l| l.insert(1, json!({ "b": 4 }))),
            &text.replace("---\n# two", "---\nb: 4\n---\n# two"),
        );
    }

    #[test]
    fn line_ends_stay() {
        check(
            "a: 1\r\nb: 2",
            |v| v["c"] = json!([{}]),
            "a: 1\r\nb: 2\r\nc:\r\n  - {}\r\n",
        );
    }

    /// Whether each reader of YAML gives this scalar the same meaning. `false` if in doubt.
    fn is_clear(text: &str, value: &Value) -> bool {
        match value {
            Value::Number(_) => {
                !text.contains(['e', 'E']) && serde_json::from_str::<Number>(text).is_ok()
            }
            Value::String(_) => {
                !text.starts_with(|c: char| c.is_ascii_digit() || "+-.=<".contains(c))
                    && !is_word(text)
            }
            _ => true,
        }
    }

    /// Each text that a reader could take for something else is in quotes.
    #[test]
    fn a_text_stays_a_text() {
        for text in [
            "",
            " a",
            "a ",
            "a:",
            "a: b",
            "a #b",
            "yes",
            "No",
            "null",
            "~",
            "1",
            "1.5",
            "0x1F",
            "-",
            "- a",
            "2001-12-14",
            "1:30",
            ".inf",
            "<<",
            "=",
            "a\nb",
            "é",
            "\u{7f}\u{85}\u{feff}",
            "a,b",
            "[a]",
            "{a}",
            "*a",
            "&a",
            "!a",
            "|",
            "%a",
            "@a",
            "`a",
            "\"a\"",
            "'a'",
            "---",
        ] {
            let new = json!({ text: text, "list": [text], "map": { "x": [{ text: text }] } });
            let out = write(&new).unwrap();
            let read = read(&out).unwrap_or_else(|e| panic!("{e}\n{out}"));
            assert_eq!(read.value(), new, "{out}");
            for event in Parser::new_from_str(&out) {
                if let (Event::Scalar(text, ScalarStyle::Plain, ..), _) = event.unwrap() {
                    assert!(is_clear(&text, &plain(&text).unwrap()), "{out}");
                }
            }
        }
        for number in [json!(1e300), json!(-2.5e-9), json!(u64::MAX), json!(-0.0)] {
            assert_eq!(value(&write(&number).unwrap()), number);
        }
        assert_eq!(write(&json!(1e300)).unwrap(), "1.0e+300\n");
    }

    /// The last resort, for a layout that an edit can't change in place.
    #[test]
    fn a_file_that_is_written_anew_keeps_the_comments_at_its_top() {
        let old = "# Why this file exists\n\na: 1 # gone\n---\na: 2\n";
        let new = json!([{ "b": [1] }, { "a": 3 }]);
        let out = write_again(old, &new).unwrap();
        assert_eq!(out, "# Why this file exists\n\nb: [1]\n---\na: 3\n");
        assert_eq!(value(&out), new);
        let one = write_again(old, &json!({ "a": 1 })).unwrap();
        assert_eq!(one, "# Why this file exists\n\na: 1\n");
    }

    #[test]
    fn what_has_no_clear_value_is_refused() {
        for (text, why) in [
            ("? a", "keys with `?`"),
            ("a: 0xFFFFFFFFFFFFFFFFFF", "a number is too large"),
            (
                "a: 1\na: 2",
                "a key comes twice in one map at line 2 column 1",
            ),
            ("1: a", "a key must be text"),
            ("a: &x 1\nb: *x", "anchors"),
            ("a: !!str 1", "tags"),
            ("a: .nan", "no such number at line 1 column 4"),
            ("a: [1", "isn't valid YAML at line"),
            ("# nothing\n", "no document"),
            (&"[".repeat(200), "at"),
        ] {
            let error = read(text).err().unwrap_or_else(|| panic!("{text}"));
            assert!(error.contains(why), "{text}: {error}");
        }
    }

    /// Schemas of UGAS that the hub can read, about as many lines as a small game's documents.
    const SCHEMAS: [&str; 8] = [
        "gameplay_tag",
        "curve",
        "input_action",
        "input_action_set",
        "attribute_set",
        "gameplay_controller",
        "input_modifier",
        "scene",
    ];

    /// Changes, removes and adds values at each place of real documents, schemas of UGAS in YAML
    /// and its valid cases in JSON, one at a time and then many on top of each other. No edit has
    /// to write a file anew, and no comment gets lost unless its value goes.
    #[test]
    fn it_can_edit_each_place_of_real_documents() {
        let ugas = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../gates/ugas/");
        let schemas = SCHEMAS.map(|name| {
            let file = std::path::PathBuf::from(format!("{ugas}schemas/{name}.yaml"));
            (file, Style::Yaml)
        });
        let mut cases: Vec<_> = std::fs::read_dir(format!("{ugas}conformance/valid"))
            .unwrap()
            .map(|file| (file.unwrap().path(), Style::Json))
            .collect();
        cases.sort_by(|a, b| a.0.cmp(&b.0));
        let files: Vec<_> = schemas
            .into_iter()
            .chain(cases)
            .map(|(file, style)| {
                let text = std::fs::read_to_string(file).unwrap();
                let start = value(&text);
                let mut places = Vec::new();
                find(&start, &mut String::new(), &mut places);
                (text, start, places, style)
            })
            .collect();
        // A `#/` starts a JSON pointer in a string, such as a `$ref`, not a comment.
        let comments = |text: &str| text.matches('#').count() - text.matches("#/").count();
        // The edits of one place each don't depend on each other, so they run on several threads.
        // The edits on top of each other are a case for each file.
        let mut cases = Vec::new();
        for file in 0..files.len() {
            cases.push((file, None));
        }
        for (file, (.., places, _)) in files.iter().enumerate() {
            cases.extend((0..places.len()).map(|place| (file, Some(place))));
        }
        let next = AtomicUsize::new(0);
        let edits = AtomicUsize::new(0);
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(16));
        std::thread::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    while let Some(&(file, place)) = cases.get(next.fetch_add(1, Relaxed)) {
                        let (text, start, places, style) = &files[file];
                        let Some(i) = place else {
                            let mut all = (text.clone(), start.clone());
                            for (i, place) in places.iter().enumerate() {
                                let mut new = all.1.clone();
                                if mutate(&mut new, place, i % 5) {
                                    let out = edit(&all.0, &new, *style).unwrap();
                                    assert_eq!(value(&out), new, "{place}\n{}\n->\n{out}", all.0);
                                    all = (out, new);
                                }
                            }
                            continue;
                        };
                        let place = &places[i];
                        for kind in 0..5 {
                            let mut new = start.clone();
                            if !mutate(&mut new, place, kind) {
                                continue;
                            }
                            let out = edit(text, &new, *style).unwrap();
                            assert_eq!(value(&out), new, "{place} {kind}\n{out}");
                            if kind < 3 {
                                assert_eq!(comments(&out), comments(text), "{place} {kind}\n{out}");
                            }
                            edits.fetch_add(1, Relaxed);
                        }
                    }
                });
            }
        });
        let edits = edits.into_inner();
        assert!(edits > 2000, "{edits}");
    }

    fn find(value: &Value, at: &mut String, places: &mut Vec<String>) {
        let inside: Vec<_> = match value {
            Value::Array(items) => items
                .iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            Value::Object(map) => map.iter().map(|(k, v)| (k.clone(), v)).collect(),
            _ => vec![],
        };
        for (key, value) in inside {
            let length = at.len();
            *at += &format!("/{key}");
            places.push(at.clone());
            find(value, at, places);
            at.truncate(length);
        }
    }

    /// `false` if this doesn't fit there.
    fn mutate(root: &mut Value, place: &str, kind: usize) -> bool {
        let block = json!({ "a": [{ "b": "x", "c": { "d": [true] } }, [1, 2]], "e": null });
        let is_stream = root.is_array() && place.matches('/').count() == 1;
        let Some(value) = root.pointer_mut(place) else {
            return false;
        };
        match kind {
            0 => match value {
                Value::Array(_) | Value::Object(_) => return false,
                _ => *value = json!("another"),
            },
            1 => match value {
                Value::Array(items) => items.insert(items.len() / 2, block),
                Value::Object(map) => drop(map.insert("zz".into(), block)),
                _ => return false,
            },
            2 => match value {
                Value::Array(items) => items.push(json!(3)),
                Value::Object(map) => drop(map.insert("aa".into(), json!(-1.5))),
                _ => return false,
            },
            3 if !is_stream => *value = block,
            4 if !is_stream => {
                let (parent, key) = place.rsplit_once('/').unwrap();
                match root.pointer_mut(parent).unwrap() {
                    Value::Array(items) => drop(items.remove(key.parse().unwrap())),
                    Value::Object(map) => drop(map.remove(key)),
                    _ => return false,
                }
            }
            _ => return false,
        }
        true
    }
}
