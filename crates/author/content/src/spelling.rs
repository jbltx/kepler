//! Spellings that aren't part of the format but that authors often guess, such as `op` for
//! `operation`.
//!
//! The specification lets a tool read them if it says so (§1.3). Where the author also wrote the
//! right key, nothing is changed, and the schema refuses the document.

use crate::report::{Problems, push_step};
use crate::{Kind, Map, Value};
use std::collections::BTreeMap;

/// Where the values of a rewritten document were in the document as written.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Moves {
    places: BTreeMap<String, String>,
    /// The attributes that were written with their set, such as `Vitals.Health`, by their new path.
    names: BTreeMap<String, String>,
}

impl Moves {
    /// Records that the value at `new` was at `old`, a path in the document before this change.
    pub fn add(&mut self, new: String, old: &str) {
        let old = self.written(old);
        self.places.insert(new, old);
    }

    /// Records that the map at a path was written as only the value of this key.
    pub fn expanded(&mut self, path: &str, key: &str) {
        self.add(join(path, key), path);
    }

    /// Records that an attribute was written with its set.
    pub fn with_set(&mut self, new: String, old: &str, name: String) {
        self.names.insert(new.clone(), name);
        if new != old {
            self.add(new, old);
        }
    }

    /// The name of an attribute as the author wrote it, if that was with its set.
    pub fn name_with_set(&self, path: &str) -> Option<&str> {
        self.names.get(path).map(String::as_str)
    }

    /// The path as the author knows it.
    pub fn written(&self, path: &str) -> String {
        // The nearest value that moved, from the inside out. A document can have a million moves, so
        // going through all of them for each path would take hours.
        let mut end = path.len();
        loop {
            if let Some(old) = self.places.get(&path[..end]) {
                return format!("{old}{}", &path[end..]);
            }
            match path[..end].rfind('/') {
                Some(start) => end = start,
                None => return path.into(),
            }
        }
    }
}

struct Rewriter<'a> {
    notes: &'a mut Problems,
    moves: Moves,
}

/// Writes a document as the format does, with a note for each change.
pub(crate) fn rewrite(kind: Kind, document: &mut Value, notes: &mut Problems) -> Moves {
    let mut rewriter = Rewriter {
        notes,
        moves: Moves::default(),
    };
    if let Value::Map(map) = document {
        rewriter.document(kind, map);
    }
    rewriter.moves
}

fn join(path: &str, step: &str) -> String {
    let mut path = path.to_owned();
    push_step(&mut path, step);
    path
}

impl Rewriter<'_> {
    fn document(&mut self, kind: Kind, map: &mut Map) {
        // An input mapping and the saved states have no name.
        if crate::schema::of(kind).properties.contains_key("name") {
            self.rename(map, "", &["id"], "name");
        }
        match kind {
            Kind::AttributeSet => {
                self.keyed_attributes(map);
                self.each(map, "attributes", |this, attribute, path| {
                    let guesses = ["default", "base", "initial"];
                    this.rename(attribute, path, &guesses, "defaultBaseValue");
                });
            }
            Kind::GameplayController => {
                self.each(map, "attributeSets", |this, entry, path| {
                    this.rename(entry, path, &["set"], "name");
                    this.initial(entry, path);
                });
            }
            Kind::GameplayTag => self.each(map, "tags", |this, entry, path| {
                this.rename(entry, path, &["name"], "tag");
            }),
            Kind::GameplayEffect => {
                self.duration_group(map);
                if let Some(Value::Map(period)) = map.get_mut("period") {
                    self.rename(period, "/period", &["seconds"], "period");
                }
                self.each(map, "modifiers", Self::operation);
            }
            _ => {}
        }
    }

    /// Runs a rewrite on each map in a list.
    fn each(&mut self, map: &mut Map, key: &str, rewrite: impl Fn(&mut Self, &mut Map, &str)) {
        let Some(list) = map.get_mut(key) else {
            return;
        };
        for (i, item) in list.items_mut().iter_mut().enumerate() {
            if let Value::Map(item) = item {
                rewrite(self, item, &format!("/{key}/{i}"));
            }
        }
    }

    fn note(&mut self, path: &str, message: impl Into<String>) {
        self.notes.add(path, "spelling", message);
    }

    /// Records that a value was somewhere else, and where that was.
    fn moved(&mut self, new: String, old_parent: &str, old_key: &str) -> String {
        let old = join(&self.moves.written(old_parent), old_key);
        self.moves.places.insert(new, old.clone());
        old
    }

    /// Renames the one guess that the map has. With two of them, or with the right key beside it,
    /// it isn't clear which value the author means.
    fn rename(&mut self, map: &mut Map, path: &str, guesses: &[&str], to: &str) {
        let written: Vec<&str> = guesses.iter().copied().filter(|key| map.has(key)).collect();
        if let ([guess], false) = (written.as_slice(), map.has(to)) {
            map.rename(guess, to);
            let old = self.moved(join(path, to), path, guess);
            self.note(
                &old,
                format!("read as `{to}`: write that instead of `{guess}`"),
            );
        }
    }

    /// `attributes` as a map from name to attribute.
    fn keyed_attributes(&mut self, map: &mut Map) {
        let Some(Value::Map(attributes)) = map.get("attributes") else {
            return;
        };
        let is_attribute = |value: &Value| value.as_map().is_some_and(|a| !a.has("name"));
        if !attributes.iter().all(|(_, value)| is_attribute(value)) {
            return;
        }
        let mut list = Vec::new();
        for (i, (name, value)) in attributes.clone().into_iter().enumerate() {
            self.moved(format!("/attributes/{i}"), "/attributes", &name);
            let mut attribute = Map::default();
            attribute.push("name", Value::Text(name));
            if let Value::Map(rest) = value {
                rest.into_iter().for_each(|(k, v)| attribute.push(k, v));
            }
            list.push(Value::Map(attribute));
        }
        map.replace("attributes", [("attributes".into(), Value::List(list))]);
        self.note(
            "/attributes",
            "read as a list: write a list of attributes, each with its `name`",
        );
    }

    /// `initial` as a map from the name of an attribute to its value.
    fn initial(&mut self, entry: &mut Map, path: &str) {
        if entry.has("attributes") {
            return;
        }
        let Some(Value::Map(values)) = entry.get("initial") else {
            return;
        };
        let initial = join(path, "initial");
        let mut list = Vec::new();
        for (i, (name, value)) in values.clone().into_iter().enumerate() {
            let new = format!("{path}/attributes/{i}");
            self.moved(new.clone(), &initial, &name);
            self.moved(join(&new, "baseValue"), &initial, &name);
            let attribute = [
                ("name".into(), Value::Text(name)),
                ("baseValue".into(), value),
            ];
            list.push(Value::Map(attribute.into_iter().collect()));
        }
        entry.replace("initial", [("attributes".into(), Value::List(list))]);
        self.moved(join(path, "attributes"), path, "initial");
        self.note(
            &initial,
            "read as `attributes`: write that, a list of maps with `name` and `baseValue`",
        );
    }

    /// `duration: {policy, seconds}`.
    fn duration_group(&mut self, map: &mut Map) {
        let Some(Value::Map(group)) = map.get("duration") else {
            return;
        };
        let (policy, seconds) = (group.get("policy"), group.get("seconds"));
        let known = |key: &str| key == "policy" || key == "seconds";
        let policy_fits = policy.is_none_or(|policy| match policy.as_text() {
            Some("HasDuration") => seconds.is_some(),
            Some("Instant" | "Infinite") => true,
            _ => false,
        });
        let seconds_fit = seconds.is_none_or(|s| matches!(s, Value::Number(n) if *n > 0.0));
        if map.has("durationPolicy")
            || group.is_empty()
            || !group.iter().all(|(key, _)| known(key))
            || !policy_fits
            || !seconds_fit
        {
            return;
        }
        let policy = policy.map(|policy| ("durationPolicy".into(), policy.clone()));
        let seconds = seconds.map(|seconds| ("duration".into(), seconds.clone()));
        let entries: Vec<(String, Value)> = policy.into_iter().chain(seconds).collect();
        map.replace("duration", entries);
        self.moved("/durationPolicy".into(), "/duration", "policy");
        self.moved("/duration".into(), "/duration", "seconds");
        self.note(
            "/duration",
            "read as `durationPolicy` and `duration`: write those two keys, with a number for `duration`",
        );
    }

    fn operation(&mut self, modifier: &mut Map, path: &str) {
        let key = if modifier.has("operation") {
            "operation"
        } else {
            "op"
        };
        let written = modifier.get(key).and_then(Value::as_text);
        let (name, lower) = match written {
            Some("add") => ("Add", true),
            Some("addPost") => ("AddPost", true),
            Some("multiply") => ("Multiply", true),
            Some("override") => ("Override", true),
            Some("Add" | "AddPost" | "Multiply" | "Override") => ("", false),
            // Not an operation, so the schema has to see it.
            _ => return,
        };
        if modifier.has("op") && modifier.has("operation") {
            return;
        }
        if lower {
            self.note(
                &join(path, key),
                format!("read as `{name}`: write it with a capital"),
            );
            modifier.replace(key, [(key.into(), Value::Text(name.into()))]);
        }
        self.rename(modifier, path, &["op"], "operation");
    }
}
