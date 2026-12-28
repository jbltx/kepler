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
//!   Each conflict is at the place that changed, or that was read, whichever is smaller. A read of
//!   a whole document meets any change in it, but only at that change.
//! - **To settle conflicts**, the agent sends an edit that names all these paths, as reads or as
//!   changes, from the revision of the conflict. A whole document stands for all paths in it, and a
//!   workspace rests on no more documents than one edit can name. So one edit is always enough. What the
//!   workspace had changed at one of them is replaced by what this edit does there. Its other
//!   changes stay.
//!   [`Request::Settle`](kepler_protocol::hub::Request::Settle) writes that edit for the agent, with
//!   "take theirs" or "keep mine" at each path. `settle.rs` says how.
//! - **Submitting** merges all changes as one edit, all or nothing, with the rebase, the conflicts,
//!   the claims and the permissions of any edit. If it conflicts, the workspace stays.
//!
//! **How long it lives.** It belongs to an agent and not to a session, because sessions end with the
//! hub and with their lease. So it is still there after a restart, for the next session of that agent.
//! It ends when it is submitted or discarded, or a week after its last edit.
//!
//! **What it costs.** The log keeps the changes and not the documents, until the submit logs what
//! changed in each document once. An agent has at most [`MAX_WORKSPACES`], and each has a limit.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    AgentId, Path, Revision, SessionId, WorkspaceId,
    edit::Change,
    hub::{Code, Link, Refusal, Reply, Untrusted},
};
use serde::{Deserialize, Serialize};

use crate::{Hub, MAX_ITEMS, data, edits::documents, files::New, refuse, state::Changed};

/// The most workspaces of one agent.
const MAX_WORKSPACES: usize = 4;
/// The most changes in one, and the most paths that it rests on. These are in at most [`MAX_ITEMS`]
/// documents.
const MAX_CHANGES: usize = 1024;
/// Milliseconds after its last edit.
const LIFE: u64 = 7 * 24 * 60 * 60 * 1000;

pub(crate) struct Workspace {
    pub agent: AgentId,
    /// Nothing in `touched` changed between the last edit and this revision.
    pub base: Revision,
    /// What the changes read and write. None of them holds another.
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
        /// This and the links are only for whoever looks into the log later.
        why: Untrusted,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        links: Vec<Link>,
    },
    /// Submitted or discarded. A submit has its merge in the same line.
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
                links: _,
            } => {
                if let Some(workspace) = all.get_mut(&workspace) {
                    workspace.edited = time;
                    workspace.base = base;
                    add(&mut workspace.touched, touched);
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

/// Adds paths, without those that another one holds. They would conflict with nothing more.
fn add(touched: &mut BTreeSet<Path>, new: impl IntoIterator<Item = Path>) {
    for path in new {
        if !touched.iter().any(|known| holds(known, &path)) {
            touched.retain(|known| !holds(&path, known));
            touched.insert(path);
        }
    }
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
        let lost: Vec<_> = writes
            .iter()
            .filter(|w| theirs.keys().any(|place| place.overlaps(w)))
            .collect();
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

    /// The conflicts, with those inside one of its writes moved to that write. A write is one
    /// value, so a settle takes it or leaves it whole: mine at a child would lose the write, and
    /// theirs would lose its other parts. A read stays narrow, as it changes nothing.
    pub fn widen(&self, mut found: BTreeMap<Path, Changed>) -> BTreeMap<Path, Changed> {
        for write in self.changes.iter().map(Change::writes) {
            let inside: Vec<Path> = found
                .keys()
                .filter(|place| holds(&write, place) && !holds(place, &write))
                .cloned()
                .collect();
            let newest = inside
                .iter()
                .filter_map(|place| found.remove(place))
                .max_by_key(|changed| changed.revision);
            if let Some(newest) = newest {
                found.insert(write, newest);
            }
        }
        found
    }

    /// An edit that settles a conflict has to change something. So one change always has room there.
    /// Otherwise a full workspace could neither settle it nor submit.
    pub fn check_room(
        &self,
        kept: &[Change],
        new: &[Change],
        touched: &BTreeSet<Path>,
        settles: bool,
    ) -> Result<(), Refusal> {
        let all: Vec<_> = kept.iter().chain(new).collect();
        let mut paths = self.touched.clone();
        add(&mut paths, touched.iter().cloned());
        let mut room = data::MAX_BYTES;
        let is_full = all.len() > MAX_CHANGES || !data::fits(&all, &mut room);
        if documents(&paths).len() > MAX_ITEMS
            || paths.len() > MAX_CHANGES
            || is_full && !(settles && new.len() == 1)
        {
            let most = data::MAX_BYTES >> 20;
            return refuse(
                Code::BadRequest,
                format!(
                    "a workspace reads and changes at most {MAX_CHANGES} paths in {MAX_ITEMS} \
                     documents, with {MAX_CHANGES} changes and {most} MiB. Submit it, and go on in \
                     a new one. If it conflicts, settle that first: one change in these documents \
                     always has room, and a whole document in `reads` stands for all its paths"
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

    /// The conflicts that an edit or a settle of a workspace leaves, and whether it settles one.
    ///
    /// It meets what changed after `base` at the paths it touches. The conflicts of the workspace
    /// stay, unless one of these paths holds the place of one: then it saw the new value there.
    pub(crate) fn left_over(
        &self,
        workspace: &Workspace,
        base: Revision,
        touched: &BTreeSet<Path>,
    ) -> (BTreeMap<Path, Changed>, bool) {
        let mut changed = workspace.widen(self.state.changed_since(base, touched.clone()));
        let old = self.conflicts_of(workspace);
        let is_seen = |place: &Path| touched.iter().any(|path| holds(path, place));
        let settles = old.keys().any(is_seen);
        for (place, then) in old {
            if !is_seen(&place) {
                changed.retain(|known, _| !holds(&place, known));
                changed.insert(place, then);
            }
        }
        (changed, settles)
    }

    /// The conflicts of a workspace, each at the place that a settle names.
    pub(crate) fn conflicts_of(&self, workspace: &Workspace) -> BTreeMap<Path, Changed> {
        let found = (self.state).changed_since(workspace.base, workspace.touched.clone());
        workspace.widen(found)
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
