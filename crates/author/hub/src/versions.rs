//! The versions of a document. The newest one is in memory, and the others are only in the log.
//!
//! A small change goes into the log as a patch of the version before it. Sometimes the whole text
//! comes again: once the patches since then are as large as the text, or many. So the log grows with
//! what changed, and an old version is never far from a whole text.

use std::{io::Read, sync::Arc};

use kepler_protocol::{
    ContentHash, Path, Revision,
    hub::{Code, Refusal},
    playtest::Script,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    LOG, data,
    disk::{Disk, Reader},
    files::{damaged, disk, read_record},
    patch::{self, Splice},
    refuse,
    state::{Record, State},
};

/// The most patches in a row. An old version has to read them all.
const MAX_PATCHES: usize = 1000;

/// The text of a document. `None` if there is no such file.
pub(crate) type Content = Option<Arc<String>>;

/// What a file holds from now on.
#[derive(Serialize, Deserialize)]
pub(crate) struct FileVersion {
    pub doc: String,
    /// A hub from before the patches can't read one. So it refuses the log, and doesn't take the
    /// file for a removed one.
    pub text: Stored,
    /// Whether the hub has to write it. Otherwise it was found like this.
    pub write: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum Stored {
    /// `None` if there is no file.
    Whole(Option<String>),
    /// Of the version before.
    Patch(Vec<Splice>),
}

impl Stored {
    /// `None` if it is a patch of something else.
    pub fn after(self, before: &Content) -> Option<Content> {
        match self {
            Self::Whole(text) => Some(text.map(Arc::new)),
            Self::Patch(patch) => {
                let text = patch::apply(before.as_ref()?, &patch)?;
                Some(Some(Arc::new(text)))
            }
        }
    }

    /// About how much a patch takes in the log.
    pub fn patched(&self) -> Option<usize> {
        match self {
            Self::Whole(_) => None,
            Self::Patch(patch) => Some(patch::size(patch)),
        }
    }
}

/// A line of the log, in bytes.
#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub at: u64,
    pub length: usize,
}

struct Version {
    revision: Revision,
    line: Place,
    /// Which of the files in that line.
    file: usize,
    is_whole: bool,
}

/// What the hub saw of a document.
#[derive(Default)]
pub(crate) struct Document {
    /// As its author spelled it. Also there if the document is gone.
    pub name: String,
    pub latest: Content,
    /// Oldest first.
    versions: Vec<Version>,
    /// How many patches there are since the last whole text, and about how many bytes they take.
    patches: usize,
    patched: usize,
}

impl Document {
    /// `patched` is what the version takes if it is a patch.
    pub fn push(
        &mut self,
        latest: Content,
        revision: Revision,
        (line, file): (Place, usize),
        patched: Option<usize>,
    ) {
        self.latest = latest;
        self.versions.push(Version {
            revision,
            line,
            file,
            is_whole: patched.is_none(),
        });
        match patched {
            Some(size) => {
                self.patches += 1;
                self.patched += size;
            }
            None => (self.patches, self.patched) = (0, 0),
        }
    }

    /// Makes a patch of a new text, if that is worth it.
    pub fn shorten(&self, text: &mut Stored) {
        let (Some(old), Stored::Whole(Some(new))) = (&self.latest, &*text) else {
            return;
        };
        let patch = patch::between(old, new);
        if self.patches < MAX_PATCHES
            && self.patched + patch::size(&patch) < new.len()
            // The log is all that there is of it, so this must be right.
            && patch::apply(old, &patch).as_ref() == Some(new)
        {
            *text = Stored::Patch(patch);
        }
    }

    /// The place in the list of the version at a revision.
    fn at(&self, revision: Revision) -> Option<usize> {
        let after = self.versions.partition_point(|v| v.revision <= revision);
        after.checked_sub(1)
    }

    fn version(&self, disk: &dyn Disk, at: usize) -> Result<Content, Refusal> {
        let versions = &self.versions;
        if at + 1 >= versions.len() {
            return Ok(self.latest.clone());
        }
        let whole = versions[..=at].iter().rposition(|version| version.is_whole);
        let mut content = None;
        for version in &versions[whole.unwrap_or(0)..=at] {
            let mut files = read_line(disk, version.line)?.files.into_iter();
            let stored = files.nth(version.file).map(|file| file.text);
            let next = stored.and_then(|stored| stored.after(&content));
            content = next.map_or_else(|| damaged("a line"), Ok)?;
        }
        Ok(content)
    }
}

/// A value at some revision, as the hub knew it then.
#[derive(Clone, Debug, PartialEq)]
pub enum Known {
    Value(Value),
    /// The document was there, without this value.
    NoValue,
    /// There was no such document: it was removed, or nobody had made it yet.
    NoDocument,
    /// The hub hadn't seen the document yet. It learns of one when somebody first needs it, so the
    /// document may have been there.
    Unseen,
}

impl State {
    pub fn value(&self, disk: &dyn Disk, path: &Path, at: Revision) -> Result<Known, Refusal> {
        if at > self.revision {
            return refuse(Code::BadRequest, "the hub isn't at that revision yet");
        }
        let Some(document) = self.document(path.doc()) else {
            return Ok(Known::Unseen);
        };
        let Some(at) = document.at(at) else {
            return Ok(Known::Unseen);
        };
        let Some(text) = document.version(disk, at)? else {
            return Ok(Known::NoDocument);
        };
        let value = data::parse(path.doc(), &text);
        let value = value.as_ref().and_then(|v| v.pointer(path.pointer()));
        Ok(value.map_or(Known::NoValue, |value| Known::Value(value.clone())))
    }

    /// A document that the hub maybe saw only after that revision. Until then nobody had changed it
    /// through the hub, so it was what the hub saw first.
    pub fn at_or_first(
        &self,
        disk: &dyn Disk,
        doc: &str,
        revision: Revision,
    ) -> Result<Content, Refusal> {
        match self.document(doc) {
            Some(document) => document.version(disk, document.at(revision).unwrap_or(0)),
            None => Ok(None),
        }
    }

    /// The script of a playtest that came with its call.
    pub fn script(&self, disk: &dyn Disk, hash: &ContentHash) -> Result<Option<Script>, Refusal> {
        let line = self.scripts.get(hash).map(|place| read_line(disk, *place));
        Ok(line.transpose()?.and_then(|line| line.script))
    }
}

/// Reads a line of the log again.
fn read_line(from: &dyn Disk, Place { at, length }: Place) -> Result<Record, Refusal> {
    let mut line = vec![0; length];
    let mut log = Reader {
        disk: from,
        file: LOG,
        at,
    };
    disk(log.read_exact(&mut line))?;
    read_record(&line).map_or_else(|| damaged("a line"), Ok)
}
