//! Values inside documents.

use std::io::{self, Write};

use kepler_protocol::{Path, edit::Change, hub::Read};
use serde::Serialize;
use serde_json::Value;

/// The most bytes in one document, and in the values or entries of one reply.
pub(crate) const MAX_BYTES: usize = 4 << 20;
/// The most bytes of a path after its `#`.
pub(crate) const MAX_POINTER: usize = 1 << 10;

pub(crate) fn is_data(path: &Path) -> bool {
    let name = path.doc().as_bytes();
    name.len() > 5 && name[name.len() - 5..].eq_ignore_ascii_case(b".json")
}

/// `None` if it isn't JSON, or if a key comes twice. Rewriting such a file would lose one of them.
pub(crate) fn parse(text: &str) -> Option<Value> {
    serde_json::from_str::<serde::de::IgnoredAny>(text).ok()?;
    // `Value` keeps the last of two equal keys. The protocol's types refuse them.
    let read: Read = serde_json::from_str(&format!(r#"{{"path":"a","value":{text}}}"#)).ok()?;
    read.value
}

/// `None` if the hub couldn't read it back, for example because it is nested too deep.
pub(crate) fn render(value: &Value) -> Option<String> {
    let mut writer = Limited {
        to: Vec::new(),
        room: MAX_BYTES,
    };
    serde_json::to_writer_pretty(&mut writer, value).ok()?;
    writer.write_all(b"\n").ok()?;
    let text = String::from_utf8(writer.to).ok()?;
    (parse(&text).as_ref() == Some(value)).then_some(text)
}

/// Takes the size of a value from `room`. `false` if there isn't enough.
pub(crate) fn fits(value: &impl Serialize, room: &mut usize) -> bool {
    let mut writer = Limited {
        to: io::sink(),
        room: *room,
    };
    let fits = serde_json::to_writer(&mut writer, value).is_ok();
    *room = writer.room;
    fits
}

/// Fails instead of writing more than there is room for.
struct Limited<W> {
    to: W,
    room: usize,
}

impl<W: Write> Write for Limited<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let left = self.room.checked_sub(bytes.len());
        self.room = left.ok_or_else(|| io::Error::other("too large"))?;
        self.to.write_all(bytes)?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.to.flush()
    }
}

/// Array indexes have one spelling, so `01` isn't one.
fn index(key: &str) -> Option<usize> {
    let digits = key.bytes().all(|b| b.is_ascii_digit());
    (digits && (key == "0" || !key.starts_with('0'))).then(|| key.parse().ok())?
}

/// Applies a change to a document. The error says what is wrong with the change.
pub(crate) fn apply(document: &mut Option<Value>, change: &Change) -> Result<(), &'static str> {
    const NOTHING_HOLDS: &str = "there is nothing that could hold this value. Create that first";
    let pointer = change.path().pointer();
    let Some((parent, key)) = pointer.rsplit_once('/') else {
        match change {
            Change::Set { value, .. } => *document = Some(value.get().clone()),
            Change::Remove { .. } if document.is_some() => *document = None,
            _ => return Err("there is no such document"),
        }
        return Ok(());
    };
    let key = key.replace("~1", "/").replace("~0", "~");
    let holder = document.as_mut().and_then(|d| d.pointer_mut(parent));
    match (change, holder.ok_or(NOTHING_HOLDS)?) {
        (Change::Set { value, .. }, Value::Object(map)) => {
            map.insert(key, value.get().clone());
        }
        (Change::Set { value, .. }, Value::Array(items)) => {
            let item = index(&key).and_then(|i| items.get_mut(i));
            *item.ok_or("the array has no such element. Use `insert` to add one")? =
                value.get().clone();
        }
        (Change::Insert { value, .. }, Value::Array(items)) => {
            let at = if key == "-" {
                Some(items.len())
            } else {
                index(&key).filter(|i| *i <= items.len())
            };
            items.insert(
                at.ok_or("the index is past the end of the array")?,
                value.get().clone(),
            );
        }
        (Change::Insert { .. }, _) => return Err("`insert` needs an array. Use `set` here"),
        (Change::Remove { .. }, Value::Object(map)) => {
            map.remove(&key).ok_or("there is no such value")?;
        }
        (Change::Remove { .. }, Value::Array(items)) => {
            let at = index(&key).filter(|i| *i < items.len());
            items.remove(at.ok_or("there is no such value")?);
        }
        _ => return Err(NOTHING_HOLDS),
    }
    Ok(())
}

/// More differences than this are the same as a new document.
const MANY: usize = 32;

/// Where two versions of a document differ.
pub(crate) fn differences(doc: &str, old: Option<&Value>, new: Option<&Value>) -> Vec<Path> {
    let mut found = Vec::new();
    match (old, new) {
        (Some(old), Some(new)) => compare(old, new, &mut String::new(), &mut found),
        (None, None) => {}
        _ => found.push(String::new()),
    }
    if found.len() > MANY {
        found = vec![String::new()];
    }
    let path = |pointer: String| {
        let hash = if pointer.is_empty() { "" } else { "#" };
        Path::parse(&format!("{doc}{hash}{pointer}")).ok()
    };
    found.into_iter().filter_map(path).collect()
}

/// Stops once it found more than [`MANY`].
fn compare(old: &Value, new: &Value, at: &mut String, found: &mut Vec<String>) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            let added = new.keys().filter(|key| !old.contains_key(*key));
            for key in old.keys().chain(added) {
                if found.len() > MANY {
                    return;
                }
                let name = key.replace('~', "~0").replace('/', "~1");
                compare_child(&name, old.get(key), new.get(key), at, found);
            }
        }
        // With another length, elements moved. That changes the whole array, as in `Change::writes`.
        (Value::Array(old), Value::Array(new)) if old.len() == new.len() => {
            for (i, (old, new)) in old.iter().zip(new).enumerate() {
                if found.len() > MANY {
                    return;
                }
                compare_child(&i.to_string(), Some(old), Some(new), at, found);
            }
        }
        _ if old != new => found.push(at.clone()),
        _ => {}
    }
}

fn compare_child(
    name: &str,
    old: Option<&Value>,
    new: Option<&Value>,
    at: &mut String,
    found: &mut Vec<String>,
) {
    let holder = at.len();
    if holder + 1 + name.len() > MAX_POINTER {
        // No agent can name this value. What holds it changed.
        if old != new && found.last() != Some(at) {
            found.push(at.clone());
        }
        return;
    }
    at.push('/');
    at.push_str(name);
    match (old, new) {
        (Some(old), Some(new)) => compare(old, new, at, found),
        _ => found.push(at.clone()),
    }
    at.truncate(holder);
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_comparison_stops_after_many_differences() {
        let (old, new) = (json!({ "x": vec![1; 1000] }), json!({ "x": vec![2; 1000] }));
        let mut found = Vec::new();
        compare(&old, &new, &mut String::new(), &mut found);
        assert_eq!(found.len(), MANY + 1);
        let whole = [Path::parse("a.json").unwrap()];
        assert_eq!(differences("a.json", Some(&old), Some(&new)), whole);
    }

    #[test]
    fn a_long_key_counts_as_a_change_of_what_holds_it() {
        let key = "k".repeat(MAX_POINTER);
        let document = |n: i32| json!({ "a": { &key: vec![n; 20], "b": n }, "c": 1 });
        let found = differences("a.json", Some(&document(1)), Some(&document(2)));
        let want = ["a.json#/a/b", "a.json#/a"].map(|path| Path::parse(path).unwrap());
        assert_eq!(found, want);
    }

    /// Each level of nesting indents each element below it, so the text can be much larger than
    /// the value.
    #[test]
    fn rendering_stops_at_the_limit() {
        let deep = (0..100).fold(json!(vec![1; 50_000]), |value, _| json!([value]));
        assert_eq!(render(&deep), None);
        let mut writer = Limited {
            to: Vec::new(),
            room: 1000,
        };
        assert!(serde_json::to_writer_pretty(&mut writer, &deep).is_err());
        assert!(writer.to.len() <= 1000);
    }
}
