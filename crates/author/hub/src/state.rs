//! What the log says. All of it comes from [`State::apply`], so a hub that starts again knows the
//! same as the one before it.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    AgentId, ClaimId, ContentHash, Path, Pattern, Revision, Sequence, SessionId, Text, ThreadId,
    WorkspaceId,
    edit::ChangedBy,
    hub::{Author, Claim, Entry, Event, Recipient, Role, Task, Untrusted},
    playtest::Script,
};
use serde::{Deserialize, Serialize};

use crate::{
    TASKS,
    disk::PRIVATE,
    paths::Paths,
    workspace::{Step, Workspace},
};

/// One line of the log file. It is there completely or not at all, and so is all that it says.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entries: Vec<Entry>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FileVersion>,
    /// Who gets a message to documents: whoever worked there at that moment.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub readers: Vec<AgentId>,
    /// How far an agent had read the log. It can be behind, never ahead: an agent may hear
    /// something twice after a restart, but it misses nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told: Option<(AgentId, Sequence)>,
    /// What happened to a workspace. Others don't hear of it, so it isn't an entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<Step>,
    /// What played, if the log has it nowhere else. The entry has its hash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub script: Option<Script>,
    /// The files of the records before this one are written.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub done: bool,
}

/// What a file holds from now on.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct FileVersion {
    pub doc: String,
    /// `None` if there is no file.
    pub text: Option<String>,
    /// Whether the hub has to write it. Otherwise it was found like this.
    pub write: bool,
}

/// A file that the hub has to write.
pub(crate) struct Pending {
    pub doc: String,
    pub before: Option<String>,
    pub after: Option<String>,
}

pub(crate) struct Line {
    pub entry: Entry,
    /// Only known for sessions of this hub, not after a restart.
    pub from: Option<SessionId>,
    pub readers: Vec<AgentId>,
}

pub(crate) struct Held {
    pub claim: Claim,
    pub by: Author,
    pub from: Option<SessionId>,
}

/// What the hub saw of a document.
#[derive(Default)]
struct Document {
    /// As its author spelled it. Also there if the document is gone.
    name: String,
    /// Oldest first.
    versions: Vec<(Revision, Option<String>)>,
}

/// Who last changed something, and when.
pub(crate) struct Changed {
    pub revision: Revision,
    pub by: ChangedBy,
}

#[derive(Default)]
pub(crate) struct Thread {
    pub agents: BTreeSet<AgentId>,
    pub roles: Vec<Role>,
}

#[derive(Default)]
pub(crate) struct State {
    pub log: Vec<Line>,
    pub revision: Revision,
    /// Each document that the hub saw. The key is in lower case.
    docs: BTreeMap<String, Document>,
    /// In the order they were added.
    pub tasks: Vec<Task>,
    /// Where each decision is in the log, by its file.
    pub decisions: BTreeMap<String, Sequence>,
    pub threads: BTreeMap<ThreadId, Thread>,
    pub claims: Vec<Held>,
    /// Where each claim is in the log, also after its release.
    claimed: BTreeMap<ClaimId, Sequence>,
    /// Sessions that opened and didn't close.
    pub open: Vec<Author>,
    pub told: BTreeMap<AgentId, Sequence>,
    pub workspaces: BTreeMap<WorkspaceId, Workspace>,
    /// Of playtests that came with their call.
    pub scripts: BTreeMap<ContentHash, Script>,
}

impl State {
    pub fn end(&self) -> Sequence {
        self.log
            .last()
            .map_or(Sequence(0), |line| line.entry.sequence)
    }

    /// The lines after `sequence`.
    pub fn after(&self, sequence: Sequence) -> &[Line] {
        let start = self
            .log
            .partition_point(|line| line.entry.sequence <= sequence);
        &self.log[start..]
    }

    /// What a claim is or was about.
    pub fn claimed(&self, claim: &ClaimId) -> Option<&[Pattern]> {
        let at = self.claimed.get(claim)?;
        match &self.after(Sequence(at.0 - 1)).first()?.entry.event {
            Event::Claimed { claim } => Some(&claim.what),
            _ => None,
        }
    }

    /// The place in the log before the first message to an agent by its name.
    pub fn first_message_to(&self, agent: &AgentId) -> Option<Sequence> {
        let first = self.log.iter().find(|line| {
            line.readers.contains(agent)
                || matches!(&line.entry.event, Event::Said { to: Recipient::Agent(a), .. } if a == agent)
        });
        first.map(|line| Sequence(line.entry.sequence.0 - 1))
    }

    /// What the hub last knew of a document. `None` if it never saw it.
    pub fn latest(&self, doc: &str) -> Option<&Option<String>> {
        let versions = &self.docs.get(&doc.to_ascii_lowercase())?.versions;
        versions.last().map(|(_, text)| text)
    }

    /// A document at some revision. `None` if the hub didn't know it then.
    pub fn at(&self, doc: &str, revision: Revision) -> Option<&Option<String>> {
        let versions = &self.docs.get(&doc.to_ascii_lowercase())?.versions;
        let known = versions.iter().rfind(|(since, _)| *since <= revision);
        known.map(|(_, text)| text)
    }

    /// The same for a document that the hub maybe saw only later. Until then nobody had changed it
    /// through the hub, so it was what the hub saw first.
    pub fn at_or_first(&self, doc: &str, revision: Revision) -> Option<&str> {
        let first = || self.docs.get(&doc.to_ascii_lowercase())?.versions.first();
        let text = self
            .at(doc, revision)
            .or_else(|| first().map(|(_, text)| text));
        text.and_then(Option::as_deref)
    }

    /// The names of all documents that the hub saw, in lower case.
    pub fn known(&self) -> impl Iterator<Item = &String> {
        self.docs.keys()
    }

    /// The same names as their authors spelled them.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.docs.values().map(|document| &*document.name)
    }

    /// The newest change after `base` of each path that one touched.
    pub fn changed_since(
        &self,
        base: Revision,
        touched: BTreeSet<Path>,
    ) -> BTreeMap<Path, Changed> {
        let index = |paths: &BTreeSet<Path>| {
            let mut index = Paths::default();
            index.extend(paths.iter().cloned());
            index
        };
        let (mut left, mut found) = (touched, BTreeMap::new());
        let mut quick = index(&left);
        for line in self.log.iter().rev() {
            let (revision, paths, by) = match (&line.entry.event, &line.entry.by) {
                (
                    Event::Merged {
                        revision,
                        paths,
                        why,
                        ..
                    },
                    Some(by),
                ) => {
                    let (agent, why) = (by.agent.clone(), why.clone());
                    (revision, paths, ChangedBy::Agent { agent, why })
                }
                (Event::ChangedOutside { revision, paths }, _) => {
                    (revision, paths, ChangedBy::Outside)
                }
                _ => continue,
            };
            if *revision <= base || left.is_empty() {
                break;
            }
            for path in paths.iter().map(|path| &path.untrusted_path) {
                // Rarely true, and each time there are fewer left.
                if quick.overlaps(path) {
                    let changed = left.extract_if(.., |touched| touched.overlaps(path));
                    found.extend(changed.map(|touched| {
                        let (revision, by) = (*revision, by.clone());
                        (touched, Changed { revision, by })
                    }));
                    quick = index(&left);
                }
            }
        }
        found
    }

    /// Returns the files to write.
    pub fn apply(&mut self, record: Record, from: Option<&SessionId>) -> Vec<Pending> {
        if let Some((agent, sequence)) = record.told {
            self.told.insert(agent, sequence);
        }
        for entry in record.entries {
            if let Event::Played { script: hash, .. } | Event::Unfinished { script: hash, .. } =
                &entry.event
                && let Some(script) = &record.script
            {
                self.scripts.insert(*hash, script.clone());
            }
            self.enter(&entry, &record.files, &record.readers, from);
            self.log.push(Line {
                entry,
                from: from.cloned(),
                readers: record.readers.clone(),
            });
        }
        let mut pending = Vec::new();
        for FileVersion { doc, text, write } in record.files {
            if text.is_none() {
                self.decisions.remove(&doc);
            }
            let Document { name, versions } =
                self.docs.entry(doc.to_ascii_lowercase()).or_default();
            // An edit can spell a document that is there in another way than the disk.
            let is_new = versions.last().is_none_or(|(_, text)| text.is_none());
            if name.is_empty() || text.is_some() && (is_new || !write) {
                name.clone_from(&doc);
            }
            if write {
                pending.push(Pending {
                    doc,
                    before: versions.last().and_then(|(_, text)| text.clone()),
                    after: text.clone(),
                });
            }
            versions.push((self.revision, text));
        }
        if let Some(step) = record.workspace {
            step.apply(&mut self.workspaces);
        }
        pending
    }

    fn enter(
        &mut self,
        entry: &Entry,
        files: &[FileVersion],
        readers: &[AgentId],
        from: Option<&SessionId>,
    ) {
        match &entry.event {
            Event::Opened { .. } => self.open.extend(entry.by.clone()),
            Event::Closed => {
                let closed = self
                    .open
                    .iter()
                    .position(|open| Some(open) == entry.by.as_ref());
                if let Some(i) = closed {
                    self.open.remove(i);
                }
            }
            Event::Merged { revision, .. } => self.revision = *revision,
            Event::ChangedOutside { revision, .. } => {
                self.revision = *revision;
                let tasks = files.iter().filter(|file| file.doc.starts_with(TASKS));
                for text in tasks.filter_map(|file| file.text.as_deref()) {
                    // The hub checked it before it logged this.
                    if let Ok(task) = serde_json::from_str(text) {
                        self.put_task(task);
                    }
                }
            }
            Event::Claimed { claim } => {
                self.claimed.insert(claim.id.clone(), entry.sequence);
                self.claims.extend(entry.by.clone().map(|by| Held {
                    claim: claim.clone(),
                    by,
                    from: from.cloned(),
                }));
            }
            Event::Released { claim } => self.claims.retain(|held| held.claim.id != *claim),
            Event::Said { thread, to, .. } => {
                let thread = self.threads.entry(thread.clone()).or_default();
                thread
                    .agents
                    .extend(entry.by.iter().map(|by| by.agent.clone()));
                thread.agents.extend(readers.iter().cloned());
                match to {
                    Recipient::Agent(agent) => {
                        thread.agents.insert(agent.clone());
                    }
                    Recipient::Role(role) if !thread.roles.contains(role) => {
                        thread.roles.push(*role);
                    }
                    Recipient::Role(_) | Recipient::Documents(_) => {}
                }
            }
            Event::TaskAdded { task } => self.put_task(task.clone()),
            Event::TaskUpdated { task, state } => {
                if let Some(known) = self.tasks.iter_mut().find(|known| known.id == *task) {
                    known.state = state.clone();
                }
            }
            // A decision is always alone in its record, with its file.
            Event::Decided { .. } => {
                for file in files {
                    self.decisions.insert(file.doc.clone(), entry.sequence);
                }
            }
            // They change nothing in the project.
            Event::Played { .. }
            | Event::Conflicted { .. }
            | Event::Unfinished { .. }
            | Event::SubmitStopped { .. } => {}
            // Nothing makes these yet.
            Event::Withdrawn { .. }
            | Event::Broken { .. }
            | Event::GameStarted { .. }
            | Event::GameEnded { .. } => {}
        }
    }

    fn put_task(&mut self, task: Task) {
        match self.tasks.iter_mut().find(|known| known.id == task.id) {
            Some(known) => *known = task,
            None => self.tasks.push(task),
        }
    }
}

pub(crate) fn untrusted(text: &Text) -> Untrusted {
    Untrusted {
        untrusted_text: text.as_str().into(),
    }
}

pub(crate) fn is_private(doc: &str) -> bool {
    let first = doc.split('/').next().unwrap_or_default();
    first.eq_ignore_ascii_case(PRIVATE)
}
