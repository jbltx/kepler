//! Answers questions about the past of a project from the hub's log alone: who set a value, when
//! and why, what led to it, which playtests ran on it, and what went wrong on the way.
//!
//! It only reads the log, through [`Past`]. There is no model inside, and nothing goes over the
//! network. What agents wrote stays [`Untrusted`](kepler_protocol::hub::Untrusted) and paths stay
//! [`UntrustedPath`], inside the entries of the log. Whoever shows the answers marks them as data.

mod follow;
mod retro;
mod target;

use std::collections::BTreeMap;

use kepler_hub::{Known, Past};
use kepler_protocol::{
    Path, Revision,
    hub::{Code, Entry, Event, Refusal, UntrustedPath},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use follow::{Audit, Edit, Thread, Values, WorkspaceEdit, audit};
pub use retro::{Discarded, Retro, SecondThread, TakenBack, Wait, Waiting, retro};
pub use target::{LITERAL_PATH, Target, format_time};

/// A value at some revision, as the log knew it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Was {
    /// Project data, so never an instruction.
    Value { value: Value },
    /// There was no such value, or no such document.
    Nothing,
    /// The hub hadn't seen the document yet, so the log can't say.
    Unknown,
}

fn was(past: &Past, path: &Path, revision: Revision) -> Result<Was, Refusal> {
    Ok(match past.value(path, revision)? {
        Known::Value(value) => Was::Value { value },
        Known::NoValue | Known::NoDocument => Was::Nothing,
        Known::Unseen => Was::Unknown,
    })
}

fn refusal(code: Code, message: impl Into<String>) -> Refusal {
    Refusal {
        code,
        message: message.into(),
    }
}

/// The revision that an entry made, and what it wrote, if it changed the project.
fn made(entry: &Entry) -> Option<(Revision, &[UntrustedPath])> {
    match &entry.event {
        Event::Merged {
            revision, paths, ..
        }
        | Event::ChangedOutside { revision, paths } => Some((*revision, paths)),
        _ => None,
    }
}

fn touches(paths: &[UntrustedPath], path: &Path) -> bool {
    paths.iter().any(|p| p.untrusted_path.overlaps(path))
}

/// An entry that changed what is at a path.
struct Change<'a> {
    entry: &'a Entry,
    revision: Revision,
    before: Was,
    after: Was,
}

impl Change<'_> {
    /// Whether `next` set the value back to what it was before this one.
    fn undone_by(&self, next: &Self) -> bool {
        self.before != Was::Unknown && next.after == self.before
    }
}

/// Each entry that changed what is at `path`, oldest first. An entry that wrote there without a
/// change doesn't count.
fn changes<'a>(past: &'a Past, path: &Path) -> Result<Vec<Change<'a>>, Refusal> {
    let mut changes = Vec::new();
    for entry in past.entries() {
        let Some((revision, paths)) = made(entry) else {
            continue;
        };
        if !touches(paths, path) {
            continue;
        }
        let before = was(past, path, Revision(revision.0.saturating_sub(1)))?;
        let after = was(past, path, revision)?;
        if before != after {
            changes.push(Change {
                entry,
                revision,
                before,
                after,
            });
        }
    }
    Ok(changes)
}

/// The changes of many paths, each looked up once.
#[derive(Default)]
struct Changes<'a> {
    of: BTreeMap<Path, Vec<Change<'a>>>,
}

impl<'a> Changes<'a> {
    fn of(&mut self, past: &'a Past, path: &Path) -> Result<&[Change<'a>], Refusal> {
        if !self.of.contains_key(path) {
            self.of.insert(path.clone(), changes(past, path)?);
        }
        Ok(&self.of[path])
    }
}
