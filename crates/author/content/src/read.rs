//! From text to trees. Nothing here knows UGAS.

use crate::report::{Problems, at};
use crate::value::clip;
use crate::{Map, Value, yaml};
use serde::de::{DeserializeSeed, Deserializer, Error, MapAccess, SeqAccess, Visitor};
use std::collections::BTreeSet;
use std::fmt;

/// The most bytes in one text.
pub const MAX_TEXT: usize = 16 << 20;
/// How deep lists and maps can be in each other.
pub const MAX_DEPTH: usize = 64;
/// The most bytes in one key.
pub const MAX_KEY: usize = 1024;
/// Roughly the memory for all documents of one text. A YAML alias costs as much as what it repeats,
/// because a few lines of aliases can stand for gigabytes.
pub(crate) const MAX_MEMORY: usize = 256 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Json,
    Yaml,
}

impl Format {
    /// The format of a file, by the end of its name.
    #[must_use]
    pub fn of(name: &str) -> Option<Self> {
        let (_, extension) = name.rsplit_once('.')?;
        match extension.to_ascii_lowercase().as_str() {
            "json" => Some(Self::Json),
            "yaml" | "yml" => Some(Self::Yaml),
            _ => None,
        }
    }
}

/// The documents of a text, except empty ones. If it isn't readable to the end, there are none.
pub(crate) fn read(text: &str, format: Format, problems: &mut Problems) -> Vec<(usize, Value)> {
    if text.len() > MAX_TEXT {
        let message = format!(
            "has {} bytes, and at most {MAX_TEXT} are allowed",
            text.len()
        );
        problems.add("", "limit", message);
        return Vec::new();
    }
    // Some editors on Windows write a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut reader = Reader {
        problems,
        path: String::new(),
        memory: MAX_MEMORY,
    };
    let documents = match format {
        Format::Yaml => yaml::read(text, &mut reader),
        Format::Json => read_json(text, &mut reader).map(|value| vec![(0, value)]),
    };
    documents.unwrap_or_else(|stop| {
        problems.add("", stop.rule, stop.message);
        Vec::new()
    })
}

pub(crate) struct Reader<'a> {
    pub problems: &'a mut Problems,
    /// Where the reader is in the document.
    pub path: String,
    memory: usize,
}

/// Why the rest of a text can't be read.
pub(crate) struct Stop {
    pub rule: &'static str,
    pub message: String,
}

impl Stop {
    pub fn limit(message: impl Into<String>) -> Self {
        Self {
            rule: "limit",
            message: message.into(),
        }
    }
}

pub(crate) const TOO_DEEP: &str = "lists and maps are more than 64 levels deep";
pub(crate) const TOO_MUCH: &str = "holds too much data";

/// What a value costs, without the values inside it.
pub(crate) fn cost(text: usize) -> usize {
    size_of::<(String, Value)>() + text
}

impl Reader<'_> {
    /// Whether there is memory left for a value.
    pub fn pay(&mut self, cost: usize) -> bool {
        let left = self.memory.checked_sub(cost);
        self.memory = left.unwrap_or(0);
        left.is_some()
    }

    /// Checks a key before its value is read. If it can't be used, the value has to be dropped.
    pub fn accepts_key(&mut self, seen: &mut BTreeSet<String>, key: &str) -> bool {
        if key.len() > MAX_KEY {
            let message = format!("the key {:?} has more than {MAX_KEY} bytes", clip(key));
            self.problems.add(&self.path, "limit", message);
            return false;
        }
        let new = seen.insert(key.into());
        if !new {
            at(&mut self.path, key, |path| {
                let message = "this key is written twice in the same map: keep one";
                self.problems.add(path, "duplicate", message);
            });
        }
        new
    }
}

fn read_json(text: &str, reader: &mut Reader) -> Result<Value, Stop> {
    let mut json = serde_json::Deserializer::from_str(text);
    let value = Json { reader, depth: 0 }.deserialize(&mut json);
    let value = value.and_then(|value| json.end().map(|()| value));
    value.map_err(|error| {
        let message = error.to_string();
        let limit = message.starts_with(TOO_DEEP) || message.starts_with(TOO_MUCH);
        Stop {
            rule: if limit { "limit" } else { "syntax" },
            message: if limit {
                message
            } else {
                format!("isn't valid JSON: {message}")
            },
        }
    })
}

/// Reads one JSON value. `serde_json` alone keeps the last of two equal keys.
struct Json<'a, 'b> {
    reader: &'a mut Reader<'b>,
    depth: usize,
}

impl Json<'_, '_> {
    fn pay<E: Error>(&mut self, text: usize) -> Result<(), E> {
        if self.reader.pay(cost(text)) {
            Ok(())
        } else {
            Err(E::custom(TOO_MUCH))
        }
    }

    fn deeper<E: Error>(&mut self) -> Result<usize, E> {
        self.pay(0)?;
        if self.depth == MAX_DEPTH {
            return Err(E::custom(TOO_DEEP));
        }
        Ok(self.depth + 1)
    }
}

impl<'de> DeserializeSeed<'de> for Json<'_, '_> {
    type Value = Value;

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<Value, D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Json<'_, '_> {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E: Error>(mut self) -> Result<Value, E> {
        self.pay(0)?;
        Ok(Value::Null)
    }

    fn visit_bool<E: Error>(mut self, value: bool) -> Result<Value, E> {
        self.pay(0)?;
        Ok(Value::Bool(value))
    }

    #[expect(clippy::cast_precision_loss, reason = "UGAS numbers are binary64")]
    fn visit_i64<E: Error>(self, value: i64) -> Result<Value, E> {
        self.visit_f64(value as f64)
    }

    #[expect(clippy::cast_precision_loss, reason = "UGAS numbers are binary64")]
    fn visit_u64<E: Error>(self, value: u64) -> Result<Value, E> {
        self.visit_f64(value as f64)
    }

    fn visit_f64<E: Error>(mut self, value: f64) -> Result<Value, E> {
        self.pay(0)?;
        Ok(Value::Number(value))
    }

    fn visit_str<E: Error>(mut self, text: &str) -> Result<Value, E> {
        self.pay(text.len())?;
        Ok(Value::Text(text.into()))
    }

    fn visit_seq<A: SeqAccess<'de>>(mut self, mut list: A) -> Result<Value, A::Error> {
        let depth = self.deeper()?;
        let mut items = Vec::new();
        loop {
            let reader = &mut *self.reader;
            let before = reader.path.len();
            reader.path.push_str(&format!("/{}", items.len()));
            let item = list.next_element_seed(Json { reader, depth })?;
            self.reader.path.truncate(before);
            match item {
                Some(item) => items.push(item),
                None => return Ok(Value::List(items)),
            }
        }
    }

    fn visit_map<A: MapAccess<'de>>(mut self, mut entries: A) -> Result<Value, A::Error> {
        let depth = self.deeper()?;
        let mut map = Map::default();
        let mut seen = BTreeSet::new();
        while let Some(key) = entries.next_key::<String>()? {
            self.pay(key.len())?;
            let accepted = self.reader.accepts_key(&mut seen, &key);
            let reader = &mut *self.reader;
            let before = reader.path.len();
            crate::report::push_step(&mut reader.path, &key);
            let value = entries.next_value_seed(Json { reader, depth })?;
            self.reader.path.truncate(before);
            if accepted {
                map.push(key, value);
            }
        }
        Ok(Value::Map(map))
    }
}
