//! Reads the log for whoever looks into it later, such as an audit.

use std::{collections::BTreeSet, path::PathBuf};

use kepler_protocol::{
    AgentId, ContentHash, Path, Revision, Sequence, WorkspaceId,
    edit::Change,
    hub::{Code, Entry, Event, Link, Refusal, Untrusted, UntrustedPath},
    playtest::Script,
};

use crate::{
    LOG,
    disk::Folder,
    files::{disk, has_log, walk},
    refuse,
    state::{Record, State},
    versions::Known,
    workspace::Step,
};

/// What the log of a project said when this opened.
///
/// It takes no lock and writes nothing, so it works beside a hub that runs, and without one. It
/// never looks at the project's own files: they can be newer than the log.
pub struct Past {
    disk: Folder,
    state: State,
    steps: Vec<WorkspaceStep>,
}

/// Something that happened to a workspace. The others in the project don't hear of it, so it is no
/// entry.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceStep {
    pub workspace: WorkspaceId,
    /// The last entry of the log before it.
    pub after: Sequence,
    /// Milliseconds since 1970. The log doesn't have it for [`WorkspaceChange::Discarded`].
    pub time: Option<u64>,
    pub what: WorkspaceChange,
}

/// A workspace without an end is still open, or the hub forgot it a week after its last edit. The
/// log doesn't say which.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceChange {
    Forked {
        agent: AgentId,
        base: Revision,
    },
    Edited {
        /// The revision of the project that the workspace rests on since then.
        base: Revision,
        /// What it wrote, as in [`Event::Merged`].
        paths: Vec<UntrustedPath>,
        why: Untrusted,
        links: Vec<Link>,
    },
    /// The end: a submit made this revision. Its entry is the next one.
    Merged {
        revision: Revision,
    },
    /// The end: its agent threw it away.
    Discarded,
}

impl Past {
    /// # Errors
    /// [`Code::NotFound`] if the project has no log. Otherwise if the disk fails or the log is
    /// damaged. The message says where.
    pub fn open(project: impl Into<PathBuf>) -> Result<Self, Refusal> {
        let folder = disk(Folder::unlocked(project))?;
        let (mut state, mut steps) = (State::default(), Vec::new());
        let has_lines = has_log(&folder)? && {
            let walked = walk(&folder, |record, place| {
                steps.extend(step(&record, state.end()));
                state.apply(record, place, None).map(|_| ())
            })?;
            // A hub that starts for the first time writes the first line now.
            walked.length > 0
        };
        if !has_lines {
            return refuse(Code::NotFound, format!("this project has no {LOG}"));
        }
        Ok(Self {
            disk: folder,
            state,
            steps,
        })
    }

    /// All entries, oldest first.
    pub fn entries(&self) -> impl DoubleEndedIterator<Item = &Entry> {
        self.state.log.iter().map(|line| &line.entry)
    }

    /// A value at a revision, as the log knew it.
    ///
    /// # Errors
    /// If the log doesn't have that revision, the disk fails, or somebody damaged the log since
    /// this opened.
    pub fn value(&self, path: &Path, revision: Revision) -> Result<Known, Refusal> {
        self.state.value(&self.disk, path, revision)
    }

    /// The script of a playtest that came with its call. `None` if the log has no such script: that
    /// of a playtest that names a document is a value at the revision that played.
    ///
    /// # Errors
    /// If the disk fails, or somebody damaged the log since this opened.
    pub fn script(&self, hash: &ContentHash) -> Result<Option<Script>, Refusal> {
        self.state.script(&self.disk, hash)
    }

    /// What happened in all workspaces, oldest first.
    #[must_use]
    pub fn workspace_steps(&self) -> &[WorkspaceStep] {
        &self.steps
    }
}

fn step(record: &Record, after: Sequence) -> Option<WorkspaceStep> {
    let (workspace, time, what) = match record.workspace.as_ref()? {
        Step::Forked {
            workspace,
            time,
            agent,
            base,
        } => {
            let (agent, base) = (agent.clone(), *base);
            let what = WorkspaceChange::Forked { agent, base };
            (workspace, Some(*time), what)
        }
        Step::Edited {
            workspace,
            time,
            base,
            changes,
            why,
            links,
            ..
        } => {
            let paths: BTreeSet<Path> = changes.iter().map(Change::writes).collect();
            let what = WorkspaceChange::Edited {
                base: *base,
                paths: paths.into_iter().map(Into::into).collect(),
                why: why.clone(),
                links: links.clone(),
            };
            (workspace, Some(*time), what)
        }
        Step::Ended { workspace } => {
            let merge = record.entries.iter().find_map(|entry| match entry.event {
                Event::Merged { revision, .. } => Some((entry.time, revision)),
                _ => None,
            });
            match merge {
                Some((time, revision)) => {
                    (workspace, Some(time), WorkspaceChange::Merged { revision })
                }
                None => (workspace, None, WorkspaceChange::Discarded),
            }
        }
    };
    Some(WorkspaceStep {
        workspace: workspace.clone(),
        after,
        time,
        what,
    })
}
