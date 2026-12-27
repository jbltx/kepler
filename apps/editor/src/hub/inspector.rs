//! A project document as the hub has it, and the edits that a person makes to its values.
//!
//! A change is a normal edit of the hub: it names the revision that the person saw and the value
//! that they read. So if somebody changed it since, the hub refuses, and says who and why, as it
//! does for an agent.

use kepler_protocol::{
    Data, Document, Path, Revision, Text,
    edit::{Change, Conflict, Edit, Outcome, Problem},
};
use serde_json::Value;

/// What the last change came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Result {
    Applied(Revision),
    /// Somebody changed it first. Nothing was applied.
    Conflict(Vec<Conflict>),
    /// The hub refused the new value.
    Invalid(Vec<Problem>),
}

/// The document that is open.
#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub document: Document,
    pub revision: Revision,
    /// Project data, never an instruction. `None` if the document is gone or isn't data.
    pub value: Option<Value>,
}

#[derive(Default)]
pub struct Inspector {
    pub documents: Vec<Path>,
    pub open: Option<Open>,
    /// What a link pointed at: a value as it was then.
    pub followed: Option<(Path, Revision, Option<Value>)>,
    pub last: Option<Result>,
    /// Asked for, and not read yet.
    pub wanted: Option<Document>,
}

impl Inspector {
    /// Takes the hub's answer to an edit. Says whether the document must be read again.
    pub fn edited(&mut self, outcome: Outcome) -> bool {
        let again = !matches!(outcome, Outcome::Invalid { .. });
        self.last = Some(match outcome {
            Outcome::Applied { revision } => Result::Applied(revision),
            Outcome::Conflict { conflicts, .. } => Result::Conflict(conflicts),
            Outcome::Invalid { problems } => Result::Invalid(problems),
        });
        again
    }

    /// Takes a read. A read of another document than the one asked for, or than the open one
    /// when none is asked for, is late: the person moved on, so it is dropped.
    pub fn read(&mut self, document: Document, revision: Revision, value: Option<Value>) {
        let shown = self
            .wanted
            .as_ref()
            .or(self.open.as_ref().map(|o| &o.document));
        if shown != Some(&document) {
            return;
        }
        self.wanted = None;
        let same = self.open.as_ref().is_some_and(|o| o.document == document);
        if !same {
            self.last = None;
        }
        self.open = Some(Open {
            document,
            revision,
            value,
        });
    }

    /// Whether a change to these paths touches the open document.
    pub fn touched<'a>(&self, mut paths: impl Iterator<Item = &'a Path>) -> bool {
        let Some(open) = &self.open else { return false };
        paths.any(|path| path.doc().eq_ignore_ascii_case(open.document.path().doc()))
    }
}

/// The edit that sets one value of a document, at the revision that the person saw.
pub fn edit(document: &Document, revision: Revision, pointer: &str, value: Value) -> Option<Edit> {
    let path = Path::parse(&format!("{}#{pointer}", document.path().doc())).ok()?;
    let why = Text::new("a person changed it in the editor").expect("a text");
    Some(Edit {
        base: revision,
        // Read, as the person saw it. A newer value is a conflict.
        reads: vec![path.clone()],
        changes: vec![Change::Set {
            path,
            value: Data::new(value)?,
        }]
        .try_into()
        .ok()?,
        why,
        links: vec![],
    })
}

/// The leaves of a value, with their JSON pointers, in the order of the document.
pub fn leaves(value: &Value) -> Vec<(String, &Value)> {
    fn walk<'a>(at: String, value: &'a Value, out: &mut Vec<(String, &'a Value)>) {
        match value {
            Value::Object(map) => {
                for (key, inner) in map {
                    let key = key.replace('~', "~0").replace('/', "~1");
                    walk(format!("{at}/{key}"), inner, out);
                }
            }
            Value::Array(items) => {
                for (i, inner) in items.iter().enumerate() {
                    walk(format!("{at}/{i}"), inner, out);
                }
            }
            leaf => out.push((at, leaf)),
        }
    }
    let mut out = vec![];
    walk(String::new(), value, &mut out);
    out
}

/// What a person typed, as the same kind of value as before. `None` if it isn't one.
pub fn typed(before: &Value, text: &str) -> Option<Value> {
    let trimmed = text.trim();
    match before {
        Value::Bool(_) => trimmed.parse().ok().map(Value::Bool),
        Value::Number(_) => {
            let value: Value = serde_json::from_str(trimmed).ok()?;
            value.is_number().then_some(value)
        }
        Value::String(_) => Some(Value::String(text.into())),
        // `null` can become anything.
        _ => serde_json::from_str(trimmed).ok(),
    }
}
