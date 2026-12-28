//! Settling the conflicts of a workspace path by path, with "take theirs" or "keep mine".
//!
//! It is the edit that `workspace.rs` asks for, which the hub writes itself:
//!
//! - **Theirs** at a path drops what the workspace changed there. The project's values stay.
//! - **Mine** at a path writes again what the workspace had changed there, on top of the newest
//!   revision. Where the workspace only read, there is nothing of its own, so the project's values
//!   stay too.
//!
//! Like that edit, it has to name all the conflicts. Then the workspace moves to the newest revision.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    Data, NonEmpty, Path, Revision, SessionId, WorkspaceId,
    edit::{Change, Outcome},
    hub::{Code, Refusal, Reply, Settled, Take, Untrusted},
};

use crate::{
    Hub, check_count,
    edits::{check_path, documents},
    files::New,
    refuse,
    workspace::{Step, holds},
};

/// The most paths that a refusal names.
const MAX_NAMED: usize = 8;

impl Hub {
    pub(crate) fn settle(
        &mut self,
        id: &SessionId,
        name: &WorkspaceId,
        base: Revision,
        settled: &NonEmpty<Settled>,
    ) -> Result<Reply, Refusal> {
        check_count(settled.len())?;
        settled
            .iter()
            .try_for_each(|settled| check_path(&settled.path))?;
        if base > self.state.revision {
            return refuse(
                Code::BadRequest,
                "the base is ahead of the hub. Use the revision of the conflict",
            );
        }
        let touched = &self.workspace(id, name)?.touched;
        let docs = touched
            .iter()
            .chain(settled.iter().map(|settled| &settled.path));
        self.sync(&documents(docs), false)?;

        let workspace = self.workspace(id, name)?;
        let asked: Vec<_> = settled.iter().map(|settled| settled.path.clone()).collect();
        let paths = self.resolve_paths(&asked, Some(workspace))?;
        let conflicts = self
            .state
            .changed_since(workspace.base, workspace.touched.clone());
        if let Some(free) = paths
            .iter()
            .find(|path| !conflicts.keys().any(|c| holds(path, c)))
        {
            let known: Vec<_> = conflicts
                .keys()
                .take(MAX_NAMED)
                .map(ToString::to_string)
                .collect();
            let message = if known.is_empty() {
                format!("{free} has no conflict to settle: this workspace has none")
            } else {
                format!(
                    "{free} has no conflict to settle. The conflicts are at {}",
                    known.join(", ")
                )
            };
            return refuse(Code::BadRequest, message);
        }
        for (i, a) in paths.iter().enumerate() {
            if paths[..i].iter().any(|b| a.overlaps(b)) {
                return refuse(
                    Code::BadRequest,
                    format!("{a} overlaps another path of this request. Settle each place once"),
                );
            }
        }

        // As in an edit: whatever came after `base`, or isn't named here, is a conflict still.
        let touched: BTreeSet<Path> = paths.iter().cloned().collect();
        let (changed, _) = self.left_over(workspace, base, &touched);
        if !changed.is_empty() {
            return self.conflict(id, (base, Some(name), false), changed);
        }

        let workspace = self.workspace(id, name)?;
        let writes: Vec<Path> = workspace.changes.iter().map(Change::writes).collect();
        let theirs = self
            .state
            .changed_since(workspace.base, writes.iter().cloned().collect());
        let (mut dropped, _) = workspace.without(&theirs);
        let mut mine = Vec::new();
        for (path, settled) in paths.iter().zip(&**settled) {
            match settled.take {
                Take::Theirs => {
                    let under = writes.iter().enumerate().filter(|(_, w)| holds(path, w));
                    dropped.extend(under.map(|(i, _)| i));
                }
                Take::Mine => {
                    let lost = dropped.iter().map(|&i| &writes[i]);
                    mine.extend(lost.filter(|w| holds(path, w)).cloned());
                }
            }
        }
        // Each place once, and not one inside another.
        let mut places: Vec<Path> = Vec::new();
        for place in mine.into_iter().collect::<BTreeSet<_>>() {
            if !mine_has(&places, &place) {
                places.retain(|known| !holds(&place, known));
                places.push(place);
            }
        }
        let changes = self.mine(&places, workspace)?;

        let kept: Vec<Change> = (workspace.changes.iter().enumerate())
            .filter(|(i, _)| !dropped.contains(i))
            .map(|(_, change)| change.clone())
            .collect();
        // A step that leaves nothing to submit would only move the workspace.
        if kept.is_empty() && changes.is_empty() {
            let message = format!(
                "this would leave the workspace with no changes, so nothing would remain to \
                 submit. Take theirs only where the conflicts are, at {}, or discard the workspace",
                conflicts
                    .keys()
                    .take(MAX_NAMED)
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return refuse(Code::BadRequest, message);
        }
        workspace.check_room(&kept, &changes, &touched, true)?;
        for change in &changes {
            self.may_write(id, change.path().doc())?;
        }
        self.check_claims(id, &changes.iter().map(Change::writes).collect())?;
        let docs = documents(changes.iter().map(Change::path));
        self.changed_files(&docs, &kept, &changes).map_err(|refusal| Refusal {
            message: format!(
                "what this workspace changed doesn't fit on the newest revision: {}. Take theirs \
                 there, and edit again",
                refusal.message
            ),
            ..refusal
        })?;

        let why = summary(&paths, settled);
        self.remember(id, touched.iter().cloned());
        let (revision, time) = (self.state.revision, self.host.now());
        self.commit(New {
            workspace: Some(Step::Edited {
                workspace: name.clone(),
                time,
                base: revision,
                touched: touched.into_iter().collect(),
                dropped,
                changes,
                why,
                links: vec![],
            }),
            ..New::default()
        })?;
        Ok(Reply::Edited {
            outcome: Outcome::Applied { revision },
        })
    }

    /// Changes that write the workspace's own values again at these places.
    fn mine(
        &self,
        places: &[Path],
        workspace: &crate::workspace::Workspace,
    ) -> Result<Vec<Change>, Refusal> {
        let ours = self.values(places, Some(workspace))?;
        let now = self.values(places, None)?;
        let (Some(ours), Some(now)) = (ours, now) else {
            return refuse(
                Code::BadRequest,
                "what this workspace changed is too large to keep in one go. Settle fewer paths at \
                 once",
            );
        };
        let mut changes = Vec::new();
        for ((place, ours), now) in places.iter().zip(ours).zip(now) {
            match ours {
                Some(value) => match Data::new(value) {
                    Some(value) => changes.push(Change::Set {
                        path: place.clone(),
                        value,
                    }),
                    None => {
                        let message = format!("{place} holds a null. Edit it instead");
                        return refuse(Code::BadRequest, message);
                    }
                },
                // The workspace removed it. So it goes, if it is there.
                None if now.is_some() => changes.push(Change::Remove {
                    path: place.clone(),
                }),
                None => {}
            }
        }
        Ok(changes)
    }
}

fn mine_has(places: &[Path], place: &Path) -> bool {
    places.iter().any(|known| holds(known, place))
}

/// For the log, in the hub's own words.
fn summary(paths: &[Path], settled: &[Settled]) -> Untrusted {
    let mut sides: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for (path, settled) in paths.iter().zip(settled) {
        let side = match settled.take {
            Take::Theirs => "took theirs at",
            Take::Mine => "kept mine at",
        };
        sides.entry(side).or_default().push(path.to_string());
    }
    let sides = sides
        .into_iter()
        .map(|(side, paths)| format!("{side} {}", paths.join(", ")));
    Untrusted {
        untrusted_text: format!("settled: {}", sides.collect::<Vec<_>>().join("; ")),
    }
}
