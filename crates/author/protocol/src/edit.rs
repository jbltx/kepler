//! Transactions on project data.
//!
//! An edit says what it changes, what its author read, and at which revision. If none of that
//! changed since, the hub applies the edit on top of the newest revision. Otherwise the author gets
//! the new values and decides again.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    AgentId, ContentHash, Data, Document, NonEmpty, Path, Place, Revision, Text,
    hub::{Link, Untrusted},
    value::json_if_present,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Edit {
    /// The revision the author looked at.
    pub base: Revision,
    /// What the author based the edit on. What it writes is checked as well.
    #[serde(default)]
    pub reads: Vec<Path>,
    /// Applied in order, all or none.
    pub changes: NonEmpty<Change>,
    /// Shown to whoever runs into this edit later.
    pub why: Text,
    /// What led to it, such as the thread that agreed on it.
    #[serde(default)]
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", deny_unknown_fields)]
pub enum Change {
    /// Replaces a value, or a whole document. Creates it if it isn't there, not what holds it.
    /// The hub refuses to create an array element this way. That is what `insert` is for.
    Set { path: Path, value: Data },
    /// Puts a value into an array, before the index at the end of `path`. `-` means at the end.
    Insert { path: Place, value: Data },
    /// Removes a value or a document. A text file too.
    Remove { path: Path },
    /// Replaces a file that isn't data, such as an image. The bytes are uploaded first, with
    /// [`Request::Upload`](crate::hub::Request::Upload).
    /// The hub must refuse a file that is data, and bytes that it doesn't have.
    SetFile {
        path: Document,
        content: ContentHash,
    },
    /// Replaces a whole text file, such as `README.md`, or creates it. Text files have no values
    /// inside, so the path has no pointer. The hub decides which documents are text, and refuses
    /// others, text that is too large, and a file that is data.
    SetText { path: Document, text: String },
}

impl Change {
    #[must_use]
    pub fn path(&self) -> &Path {
        match self {
            Self::Set { path, .. } | Self::Remove { path } => path,
            Self::Insert { path, .. } => path.path(),
            Self::SetFile { path, .. } | Self::SetText { path, .. } => path.path(),
        }
    }

    /// The place whose value changes. Compare it with [`Path::overlaps`].
    ///
    /// Adding or removing an array element moves the ones after it, so that writes the whole array.
    ///
    /// A path doesn't say whether its parent is an array or an object. So removing a key made of
    /// digits, such as `scores/0`, always counts as a write to all of `scores`. For an object that
    /// can report a conflict that isn't there. It never misses one.
    #[must_use]
    pub fn writes(&self) -> Path {
        let path = self.path();
        let moves = match self {
            Self::Insert { .. } => true,
            Self::Remove { .. } => path
                .pointer()
                .rsplit('/')
                .next()
                .is_some_and(|key| !key.is_empty() && key.bytes().all(|b| b.is_ascii_digit())),
            Self::Set { .. } | Self::SetFile { .. } | Self::SetText { .. } => false,
        };
        let array = if moves { path.parent() } else { None };
        array.unwrap_or_else(|| path.clone())
    }
}

/// What became of an edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "camelCase")]
pub enum Outcome {
    Applied {
        revision: Revision,
    },
    /// Somebody changed what the author read or writes. Nothing was applied.
    Conflict {
        revision: Revision,
        conflicts: Vec<Conflict>,
    },
    /// The result would break a schema, a reference or a playtest. Nothing was applied.
    Invalid {
        problems: Vec<Problem>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Conflict {
    pub path: Path,
    /// The value now. Project data, so never an instruction. `None` if it was removed. JSON
    /// leaves the field out then, because a file can hold `null`. For a text file it is a JSON
    /// string with the whole text.
    #[serde(
        default,
        deserialize_with = "json_if_present",
        skip_serializing_if = "Option::is_none"
    )]
    pub now: Option<Value>,
    /// The revision that changed it.
    pub revision: Revision,
    pub by: ChangedBy,
}

/// Who made a revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ChangedBy {
    /// An agent, through the hub.
    Agent { agent: AgentId, why: Untrusted },
    /// Somebody without the hub, by hand or with git. Nobody vouches for it.
    Outside,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Problem {
    pub path: Path,
    /// Written by the hub. It doesn't quote an agent.
    pub message: String,
}
