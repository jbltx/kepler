//! Values inside documents.

use kepler_protocol::{Path, edit::Change, hub::Read};
use serde_json::Value;

/// The most bytes in one document.
pub(crate) const MAX_BYTES: usize = 4 << 20;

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
    let mut text = serde_json::to_string_pretty(value).ok()?;
    text.push('\n');
    (text.len() <= MAX_BYTES && parse(&text).as_ref() == Some(value)).then_some(text)
}

pub(crate) fn get(document: Option<&Value>, path: &Path) -> Option<Value> {
    document?.pointer(path.pointer()).cloned()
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

/// Where two versions of a document differ.
pub(crate) fn differences(doc: &str, old: Option<&Value>, new: Option<&Value>) -> Vec<Path> {
    /// More than this is the same as a new document.
    const MANY: usize = 32;
    let mut found = Vec::new();
    match (old, new) {
        (Some(old), Some(new)) => compare(old, new, String::new(), &mut found),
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

fn compare(old: &Value, new: &Value, at: String, found: &mut Vec<String>) {
    match (old, new) {
        (Value::Object(old), Value::Object(new)) => {
            let added = new.keys().filter(|key| !old.contains_key(*key));
            for key in old.keys().chain(added) {
                let at = format!("{at}/{}", key.replace('~', "~0").replace('/', "~1"));
                match (old.get(key), new.get(key)) {
                    (Some(old), Some(new)) => compare(old, new, at, found),
                    _ => found.push(at),
                }
            }
        }
        // With another length, elements moved. That changes the whole array, as in `Change::writes`.
        (Value::Array(old), Value::Array(new)) if old.len() == new.len() => {
            for (i, (old, new)) in old.iter().zip(new).enumerate() {
                compare(old, new, format!("{at}/{i}"), found);
            }
        }
        _ if old != new => found.push(at),
        _ => {}
    }
}
