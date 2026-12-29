//! Reads the maps of a document so that no key is overlooked.

use crate::read::MAX_MEMORY;
use crate::report::{Problems, push_step};
use crate::value::clip;
use crate::{Document, Map, Value};

/// What a conversion finds.
#[derive(Default)]
pub(crate) struct Found {
    pub problems: Problems,
    pub notes: Problems,
    /// Roughly the memory for what was copied from one place of the documents to another.
    copied: usize,
}

impl Found {
    /// Whether there is memory for one more copy, which goes to this path. A few documents can ask
    /// for gigabytes: thousands of placements, each with its copy of a huge attribute set. The first
    /// copy that doesn't fit is a problem, and no other one fits after it.
    pub fn pay(&mut self, document: &Document, path: &str, cost: impl FnOnce() -> usize) -> bool {
        // Counting takes time too, so this stops with the copies.
        if self.copied <= MAX_MEMORY {
            self.copied = self.copied.saturating_add(cost());
            if self.copied > MAX_MEMORY {
                let message = format!(
                    "the game holds too much data: at most {} MiB fit for the copies of attribute \
                     sets that controllers have, and of controllers that placements change",
                    MAX_MEMORY >> 20
                );
                document.tell(&mut self.problems, path, "limit", message);
            }
        }
        self.copied <= MAX_MEMORY
    }

    /// Whether there is a problem at this path of a document's long form already.
    pub fn has(&self, document: &Document, path: &str) -> bool {
        let path = document.moves.written(path);
        let mut problems = self.problems.list.iter();
        problems
            .any(|p| p.source == document.source && p.document == document.index && p.path == path)
    }
}

/// One map of a document, and which of its keys were read. [`finish`](Self::finish) reports the
/// others, so what the engine can't do yet never goes missing in silence.
#[must_use = "call `finish`, or nobody hears of the keys that weren't read"]
pub(crate) struct Fields<'a> {
    pub document: &'a Document,
    map: &'a Map,
    path: String,
    read: Vec<&'static str>,
}

/// These are for people and tools.
const NO_EFFECT: [&str; 3] = ["$schema", "kind", "metadata"];

impl<'a> Fields<'a> {
    /// The root of a document. All documents are maps.
    pub fn new(document: &'a Document) -> Self {
        static EMPTY: Map = Map::EMPTY;
        Self {
            document,
            map: document.value.as_map().unwrap_or(&EMPTY),
            path: String::new(),
            read: NO_EFFECT.to_vec(),
        }
    }

    pub fn get(&mut self, key: &'static str) -> Option<&'a Value> {
        self.read.push(key);
        self.map.get(key)
    }

    pub fn text(&mut self, key: &'static str) -> Option<&'a str> {
        self.get(key)?.as_text()
    }

    pub fn number(&mut self, key: &'static str) -> Option<f64> {
        self.get(key)?.as_number()
    }

    pub fn is_true(&mut self, key: &'static str) -> bool {
        self.get(key) == Some(&Value::Bool(true))
    }

    /// A whole number, which the schema has checked. A problem if it doesn't fit its type.
    pub fn whole<T: TryFrom<i64>>(&mut self, key: &'static str, found: &mut Found) -> Option<T> {
        const EXACT: f64 = 9_007_199_254_740_992.0;
        let number = self.number(key)?;
        #[expect(clippy::cast_possible_truncation, reason = "whole, and up to 2^53")]
        let whole = (number.abs() <= EXACT).then_some(number as i64);
        let fits = whole.and_then(|whole| T::try_from(whole).ok());
        if fits.is_none() {
            let message = format!("{} is out of range", Value::Number(number).show());
            self.problem(found, key, "limit", message);
        }
        fits
    }

    /// A list of texts.
    pub fn texts(&mut self, key: &'static str) -> impl Iterator<Item = &'a str> + use<'a> {
        let list = self.get(key).and_then(Value::as_list).unwrap_or_default();
        list.iter().filter_map(Value::as_text)
    }

    pub fn point(&mut self, key: &'static str) -> Option<[f64; 3]> {
        self.numbers(key)
    }

    /// A list of exactly `N` numbers.
    pub fn numbers<const N: usize>(&mut self, key: &'static str) -> Option<[f64; N]> {
        let list = self.get(key)?.as_list()?;
        let numbers: Vec<f64> = list.iter().filter_map(Value::as_number).collect();
        numbers.try_into().ok()
    }

    pub fn map(&mut self, key: &'static str) -> Option<Self> {
        let map = self.get(key)?.as_map()?;
        Some(self.inner(map, self.at(key)))
    }

    /// A list of maps.
    pub fn maps(&mut self, key: &'static str) -> Vec<Self> {
        let list = self.get(key).and_then(Value::as_list).unwrap_or_default();
        let path = self.at(key);
        let maps = list.iter().enumerate();
        maps.filter_map(|(i, item)| Some(self.inner(item.as_map()?, format!("{path}/{i}"))))
            .collect()
    }

    fn inner(&self, map: &'a Map, path: String) -> Self {
        Self {
            document: self.document,
            map,
            path,
            read: NO_EFFECT.to_vec(),
        }
    }

    /// The entries of a map whose keys are names.
    pub fn entries(&self) -> impl Iterator<Item = (&'a str, &'a Value)> + use<'a> {
        self.map.iter()
    }

    /// The path of this map.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The path of a key.
    pub fn at(&self, key: &str) -> String {
        let mut path = self.path.clone();
        push_step(&mut path, key);
        path
    }

    pub fn problem(&self, found: &mut Found, key: &str, rule: &'static str, message: String) {
        let path = self.at(key);
        self.document
            .tell(&mut found.problems, &path, rule, message);
    }

    /// Says that a key changes nothing yet, if it is there. The game can still run.
    pub fn later(&mut self, key: &'static str, why: &str, found: &mut Found) {
        if self.get(key).is_some_and(says_something) {
            let path = self.at(key);
            let message = format!("`{key}` changes nothing yet: {why}");
            self.document
                .tell(&mut found.notes, &path, "unsupported", message);
        }
    }

    /// Reports the keys that nobody read.
    pub fn finish(self, found: &mut Found) {
        for (key, value) in self.map.iter() {
            if !self.read.contains(&key) && says_something(value) {
                let message = format!("Kepler can't use `{}` here yet", clip(key));
                self.problem(found, key, "unsupported", message);
            }
        }
    }
}

/// An empty list or map is the same as none.
fn says_something(value: &Value) -> bool {
    match value {
        Value::List(items) => !items.is_empty(),
        Value::Map(map) => !map.is_empty(),
        _ => true,
    }
}
