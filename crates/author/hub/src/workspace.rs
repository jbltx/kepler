//! An agent's own fork of the project, to try edits before others see them.
//!
//! A workspace doesn't copy documents. It is a list of changes on top of a revision, its base, and
//! the paths that these changes rest on.
//!
//! - **Edits** work as in the project, and only this agent sees them. Edits of one workspace apply in
//!   order and never conflict with each other.
//! - **The changes of others** come by themselves, as long as they touch nothing that the workspace
//!   read or changed: each read and each edit first moves its base to the newest revision. Otherwise
//!   the workspace stays where it is, and the next edit or submit answers with the conflicts.
//! - **To settle conflicts**, the agent sends an edit that names all these paths, as reads or as
//!   changes, from the revision of the conflict. What the workspace had changed at one of them is
//!   replaced by what this edit does there. Its other changes stay.
//! - **Submitting** merges all changes as one edit, all or nothing, with the rebase, the conflicts,
//!   the claims and the permissions of any edit. If it conflicts, the workspace stays.
//!
//! **How long it lives.** It belongs to an agent and not to a session, because sessions end with the
//! hub and with their lease. So it is still there after a restart, for the next session of that agent.
//! It ends when it is submitted or discarded, or a week after its last edit.
//!
//! **What it costs.** The log keeps the changes and not the documents, until the submit writes each
//! changed document once. An agent has at most [`MAX_WORKSPACES`], and each has a limit.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    AgentId, Path, Revision, SessionId, WorkspaceId,
    edit::Change,
    hub::{Code, Refusal, Reply, Untrusted},
};
use serde::{Deserialize, Serialize};

use crate::{Hub, MAX_ITEMS, data, edits::documents, files::New, refuse, state::Changed};

/// The most workspaces of one agent.
const MAX_WORKSPACES: usize = 4;
/// The most changes in one, and the most paths that it rests on.
const MAX_CHANGES: usize = 1024;
/// Milliseconds after its last edit.
const LIFE: u64 = 7 * 24 * 60 * 60 * 1000;

pub(crate) struct Workspace {
    pub agent: AgentId,
    /// Nothing in `touched` changed between the last edit and this revision.
    pub base: Revision,
    /// What the changes read and write.
    pub touched: BTreeSet<Path>,
    /// In order. They fit on top of `base`.
    pub changes: Vec<Change>,
    /// The time of the last edit, or of the fork.
    edited: u64,
}

/// What the log says about a workspace.
#[derive(Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase")]
pub(crate) enum Step {
    Forked {
        workspace: WorkspaceId,
        time: u64,
        agent: AgentId,
        base: Revision,
    },
    Edited {
        workspace: WorkspaceId,
        time: u64,
        base: Revision,
        touched: Vec<Path>,
        /// The places in the list of the changes that this edit replaces.
        #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
        dropped: BTreeSet<usize>,
        changes: Vec<Change>,
        /// Only for whoever looks into the log later.
        why: Untrusted,
    },
    /// Submitted or discarded.
    Ended { workspace: WorkspaceId },
}

impl Step {
    pub fn apply(self, all: &mut BTreeMap<WorkspaceId, Workspace>) {
        match self {
            Self::Forked {
                workspace,
                time,
                agent,
                base,
            } => {
                let new = Workspace {
                    agent,
                    base,
                    touched: BTreeSet::new(),
                    changes: vec![],
                    edited: time,
                };
                all.insert(workspace, new);
            }
            Self::Edited {
                workspace,
                time,
                base,
                touched,
                dropped,
                changes,
                why: _,
            } => {
                if let Some(workspace) = all.get_mut(&workspace) {
                    workspace.edited = time;
                    workspace.base = base;
                    workspace.touched.extend(touched);
                    let mut i = 0..;
                    workspace
                        .changes
                        .retain(|_| i.next().is_none_or(|i| !dropped.contains(&i)));
                    workspace.changes.extend(changes);
                }
            }
            Self::Ended { workspace } => {
                all.remove(&workspace);
            }
        }
    }
}

/// Whether a value is `inner` or holds it.
pub(crate) fn holds(outer: &Path, inner: &Path) -> bool {
    let rest = inner.pointer().strip_prefix(outer.pointer());
    outer.doc().eq_ignore_ascii_case(inner.doc())
        && rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// Whether the document is there after a change of the whole document. `None` for a change inside
/// one.
pub(crate) fn writes_whole(change: &Change) -> Option<bool> {
    let whole = change.path().pointer().is_empty();
    whole.then_some(!matches!(change, Change::Remove { .. }))
}

impl Workspace {
    pub fn changes_in(&self, doc: &str) -> impl Iterator<Item = &Change> {
        let changes = self.changes.iter();
        changes.filter(move |change| change.path().doc().eq_ignore_ascii_case(doc))
    }

    /// The changes without those at a place that others changed too, and the places of these in the
    /// list. What was built on one of them goes with it.
    pub fn without(&self, theirs: &BTreeMap<Path, Changed>) -> (BTreeSet<usize>, Vec<Change>) {
        let writes: Vec<_> = self.changes.iter().map(Change::writes).collect();
        let lost: Vec<_> = writes.iter().filter(|w| theirs.contains_key(w)).collect();
        let (mut dropped, mut kept) = (BTreeSet::new(), Vec::new());
        for (i, change) in self.changes.iter().enumerate() {
            if lost.iter().any(|lost| lost.overlaps(&writes[i])) {
                dropped.insert(i);
            } else {
                kept.push(change.clone());
            }
        }
        (dropped, kept)
    }

    pub fn check_room(
        &self,
        kept: &[Change],
        new: &[Change],
        touched: &BTreeSet<Path>,
    ) -> Result<(), Refusal> {
        let all: Vec<_> = kept.iter().chain(new).collect();
        let paths: BTreeSet<_> = self.touched.union(touched).collect();
        let docs = documents(all.iter().map(|change| change.path())).len();
        let mut room = data::MAX_BYTES;
        if all.len() > MAX_CHANGES
            || paths.len() > MAX_CHANGES
            || docs > MAX_ITEMS
            || !data::fits(&all, &mut room)
        {
            let most = data::MAX_BYTES >> 20;
            return refuse(
                Code::BadRequest,
                format!(
                    "a workspace has at most {MAX_CHANGES} changes in {MAX_ITEMS} documents, \
                     {MAX_CHANGES} paths that they rest on, and {most} MiB. Submit it, and go on in \
                     a new one"
                ),
            );
        }
        Ok(())
    }
}

impl Hub {
    pub(crate) fn fork(&mut self, id: &SessionId) -> Result<Reply, Refusal> {
        let agent = self.sessions[id].session.agent.clone();
        let mine = self.state.workspaces.iter();
        let mine = mine.filter(|(_, workspace)| workspace.agent == agent);
        let mine: Vec<_> = mine.map(|(name, _)| name.to_string()).collect();
        if mine.len() >= MAX_WORKSPACES {
            let message = format!(
                "an agent has at most {MAX_WORKSPACES} workspaces. Submit or discard one of {}",
                mine.join(", ")
            );
            return refuse(Code::BadRequest, message);
        }
        let workspace = WorkspaceId(self.new_id()?);
        let (revision, time) = (self.state.revision, self.host.now());
        self.commit(New {
            workspace: Some(Step::Forked {
                workspace: workspace.clone(),
                time,
                agent,
                base: revision,
            }),
            ..New::default()
        })?;
        Ok(Reply::Forked {
            workspace,
            revision,
        })
    }

    pub(crate) fn discard(
        &mut self,
        id: &SessionId,
        workspace: WorkspaceId,
    ) -> Result<Reply, Refusal> {
        self.workspace(id, &workspace)?;
        self.commit(New {
            workspace: Some(Step::Ended { workspace }),
            ..New::default()
        })?;
        Ok(Reply::Done)
    }

    /// A workspace of this session's agent. Nobody learns whether somebody else has one.
    pub(crate) fn workspace(
        &self,
        id: &SessionId,
        name: &WorkspaceId,
    ) -> Result<&Workspace, Refusal> {
        let agent = &self.sessions[id].session.agent;
        let found = self.state.workspaces.get(name);
        match found.filter(|workspace| workspace.agent == *agent) {
            Some(workspace) => Ok(workspace),
            None => refuse(
                Code::NotFound,
                "you have no such workspace. It was submitted or discarded, or had no edit for a \
                 week. Nothing was done",
            ),
        }
    }

    /// Moves a workspace to the newest revision, unless that conflicts with it.
    ///
    /// The log doesn't say this. A hub that starts again finds the same from the older base.
    pub(crate) fn catch_up(&mut self, id: &SessionId, name: &WorkspaceId) -> Result<(), Refusal> {
        let workspace = self.workspace(id, name)?;
        let touched = workspace.touched.clone();
        let is_free = self.state.changed_since(workspace.base, touched).is_empty();
        let newest = self.state.revision;
        if is_free && let Some(workspace) = self.state.workspaces.get_mut(name) {
            workspace.base = newest;
        }
        Ok(())
    }

    /// Only in memory: the next hub knows their age too.
    pub(crate) fn forget_old_workspaces(&mut self, now: u64) {
        let is_young = |workspace: &Workspace| now.saturating_sub(workspace.edited) < LIFE;
        self.state.workspaces.retain(|_, w| is_young(w));
    }
}
