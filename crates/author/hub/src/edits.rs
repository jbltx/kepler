//! Reading and changing documents, and claims on them.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    ClaimId, NonEmpty, Path, Pattern, Revision, SessionId, Text, WorkspaceId,
    edit::{Change, ChangedBy, Conflict, Edit, Outcome},
    hub::{Claim, Code, Event, Link, Read, Refusal, Reply},
};
use serde_json::Value;

use crate::{
    Hub, MAX_ITEMS, check_count, check_text, data,
    disk::Kind,
    files::New,
    refuse,
    state::{self, FileVersion, Held, is_private, untrusted},
    unsupported,
};

/// The most documents in one reply.
const MAX_DOCUMENTS: usize = 10_000;

/// The documents of some paths, each one once.
fn documents<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    let docs = paths.into_iter().map(|path| path.doc());
    let docs: BTreeMap<_, _> = docs.map(|doc| (doc.to_ascii_lowercase(), doc)).collect();
    docs.into_values().map(Into::into).collect()
}

fn check_path(path: &Path) -> Result<(), Refusal> {
    if is_private(path.doc()) {
        return refuse(Code::NotAllowed, "`.kepler` belongs to the hub");
    }
    if !data::is_data(path) {
        return refuse(
            Code::NotAllowed,
            "this hub only reads and writes `.json` documents yet",
        );
    }
    if path.pointer().len() > data::MAX_POINTER {
        let most = data::MAX_POINTER;
        return refuse(
            Code::BadRequest,
            format!("a path has at most {most} bytes after its `#`. Use the value that holds it"),
        );
    }
    Ok(())
}

/// Whether every document of `wanted` is one of `allowed`. A document is a pattern too.
///
/// `*` and `**` in `allowed` don't include a name that starts with a dot.
fn covers(allowed: &Pattern, wanted: &str) -> bool {
    let (mut allowed, mut wanted) = (allowed.as_str().split('/'), wanted.split('/'));
    loop {
        match (allowed.next(), wanted.next()) {
            (None, None) => return true,
            (Some("**"), Some(first)) => {
                return !first.starts_with('.') && !wanted.any(|name| name.starts_with('.'));
            }
            (Some("*"), Some(name)) if name != "**" && !name.starts_with('.') => {}
            (Some(a), Some(b)) if a != "*" && a.eq_ignore_ascii_case(b) => {}
            _ => return false,
        }
    }
}

impl Hub {
    fn may_write(&self, id: &SessionId, wanted: &str) -> Result<(), Refusal> {
        let member = self.member(&self.sessions[id].session.agent);
        let writes = member.map_or(&[][..], |member| &member.writes);
        if !is_private(wanted) && writes.iter().any(|allowed| covers(allowed, wanted)) {
            return Ok(());
        }
        let message = format!("this agent may not write {wanted}. Ask the owner to allow it");
        refuse(Code::NotAllowed, message)
    }

    /// The newest values, in the order of `paths`. `None` if they are too large for one reply. One
    /// value alone never is.
    fn values(&self, paths: &[Path]) -> Option<Vec<Option<Value>>> {
        let mut values = vec![None; paths.len()];
        let mut room = data::MAX_BYTES;
        for doc in documents(paths) {
            let text = self.state.latest(&doc).and_then(Option::as_deref);
            let Some(document) = text.and_then(data::parse) else {
                continue;
            };
            for (path, value) in paths.iter().zip(&mut values) {
                if path.doc().eq_ignore_ascii_case(&doc)
                    && let Some(found) = document.pointer(path.pointer())
                {
                    if paths.len() > 1 && !data::fits(found, &mut room) {
                        return None;
                    }
                    *value = Some(found.clone());
                }
            }
        }
        Some(values)
    }

    pub(crate) fn read(
        &mut self,
        id: &SessionId,
        paths: &NonEmpty<Path>,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        if workspace.is_some() {
            return unsupported();
        }
        check_count(paths.len())?;
        paths.iter().try_for_each(check_path)?;
        self.sync(&documents(paths.iter()), false)?;
        let Some(values) = self.values(paths) else {
            return refuse(
                Code::BadRequest,
                "these values are too large for one reply. Read fewer at once",
            );
        };
        let values = paths.iter().cloned().zip(values);
        let values = values.map(|(path, value)| Read { path, value }).collect();
        self.remember(id, paths.iter().cloned());
        Ok(Reply::Values {
            revision: self.state.revision,
            values,
        })
    }

    /// Later changes to these paths go into the session's inbox.
    fn remember(&mut self, id: &SessionId, paths: impl IntoIterator<Item = Path>) {
        if let Some(live) = self.sessions.get_mut(id) {
            live.reads.extend(paths);
        }
    }

    /// The value behind a link. There must be one.
    pub(crate) fn follow_value(
        &mut self,
        path: &Path,
        revision: Revision,
    ) -> Result<Value, Refusal> {
        check_path(path)?;
        if revision > self.state.revision {
            return refuse(Code::BadRequest, "the hub isn't at that revision yet");
        }
        self.sync(&documents([path]), false)?;
        let Some(text) = self.state.at(path.doc(), revision) else {
            return refuse(
                Code::NotFound,
                "the hub didn't know that document yet at that revision. Use a newer one",
            );
        };
        let document = text.as_deref().and_then(data::parse);
        match document.as_ref().and_then(|d| d.pointer(path.pointer())) {
            Some(value) => Ok(value.clone()),
            None => refuse(Code::NotFound, "there was no such value at that revision"),
        }
    }

    pub(crate) fn follow(&mut self, link: &Link) -> Result<Reply, Refusal> {
        let Link::Value { path, revision } = link else {
            return unsupported();
        };
        let value = self.follow_value(path, *revision)?;
        Ok(Reply::Values {
            revision: *revision,
            values: vec![Read {
                path: path.clone(),
                value: Some(value),
            }],
        })
    }

    pub(crate) fn list(
        &self,
        pattern: &Pattern,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        if workspace.is_some() {
            return unsupported();
        }
        let mut documents = Vec::new();
        let mut folders = vec![String::new()];
        while let Some(folder) = folders.pop() {
            let entries = self
                .disk
                .entries(&folder)
                .or_else(|e| refuse(Code::Internal, format!("the hub can't list a folder: {e}")))?;
            for (name, kind) in entries {
                let name = if folder.is_empty() {
                    name
                } else {
                    format!("{folder}/{name}")
                };
                // What has no valid name isn't a document, such as `.git`.
                let Ok(path) = Path::parse(&name) else {
                    continue;
                };
                let below = Pattern::parse(&format!("{name}/**"));
                match kind {
                    _ if is_private(&name) => {}
                    Kind::File if pattern.matches(&path) => documents.push(path),
                    Kind::Folder if below.is_ok_and(|below| below.overlaps(pattern)) => {
                        folders.push(name);
                    }
                    _ => {}
                }
            }
            if documents.len() > MAX_DOCUMENTS {
                return refuse(
                    Code::BadRequest,
                    format!("more than {MAX_DOCUMENTS} documents match. Use a narrower pattern"),
                );
            }
        }
        documents.sort();
        Ok(Reply::Documents {
            revision: self.state.revision,
            documents,
        })
    }

    pub(crate) fn edit(
        &mut self,
        id: &SessionId,
        edit: &Edit,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        if workspace.is_some() {
            return unsupported();
        }
        check_text(&edit.why)?;
        check_count(edit.reads.len())?;
        check_count(edit.changes.len())?;
        if edit.base > self.state.revision {
            return refuse(
                Code::BadRequest,
                "the edit's base is ahead of the hub. Read again and use that revision",
            );
        }
        edit.reads.iter().try_for_each(check_path)?;
        for change in &*edit.changes {
            check_path(change.path())?;
            self.may_write(id, change.path().doc())?;
            if matches!(change, Change::SetFile { .. }) {
                return refuse(Code::BadRequest, "`setFile` is for files that aren't JSON");
            }
        }

        // From here on, the hub knows what is really in the files.
        let writes: BTreeSet<Path> = edit.changes.iter().map(Change::writes).collect();
        let touched: BTreeSet<Path> = edit.reads.iter().chain(&writes).cloned().collect();
        self.sync(&documents(&touched), false)?;
        self.check_claims(id, &writes)?;
        self.remember(id, touched.iter().cloned());

        let conflicts = self.conflicts(edit.base, touched)?;
        if !conflicts.is_empty() {
            return Ok(Reply::Edited {
                outcome: Outcome::Conflict {
                    revision: self.state.revision,
                    conflicts,
                },
            });
        }

        let files = self.changed_files(&edit.changes)?;
        let revision = Revision(self.state.revision.0 + 1);
        let merged = Event::Merged {
            revision,
            paths: writes.into_iter().map(Into::into).collect(),
            why: untrusted(&edit.why),
        };
        self.commit(New {
            files,
            ..New::by(id, self.sessions[id].author(), merged)
        })?;
        Ok(Reply::Edited {
            outcome: Outcome::Applied { revision },
        })
    }

    /// A session's own edits count too. It may have sent two at once, both from the same value.
    fn conflicts(&self, base: Revision, touched: BTreeSet<Path>) -> Result<Vec<Conflict>, Refusal> {
        let changed = self.state.changed_since(base, touched);
        let paths: Vec<_> = changed.keys().cloned().collect();
        // Some of the conflicts would look like all of them.
        let Some(values) = self.values(&paths) else {
            return refuse(
                Code::BadRequest,
                "the edit conflicts, and the new values are too large for one reply. Read them in \
                 parts, and edit less at once",
            );
        };
        let conflict = |((path, change), now): ((Path, state::Changed), _)| Conflict {
            path,
            now,
            revision: change.revision,
            by: ChangedBy::Agent {
                agent: change.by.agent.clone(),
                why: change.why.clone(),
            },
        };
        Ok(changed.into_iter().zip(values).map(conflict).collect())
    }

    /// Applies the changes in order. Nothing is written yet.
    fn changed_files(&self, changes: &[Change]) -> Result<Vec<FileVersion>, Refusal> {
        let docs = documents(changes.iter().map(Change::path));
        let mut files = Vec::new();
        for doc in &docs {
            let text = self.state.latest(doc).and_then(Option::as_deref);
            let mut document = text.and_then(data::parse);
            for (i, change) in changes.iter().enumerate() {
                if change.path().doc().eq_ignore_ascii_case(doc)
                    && let Err(why) = data::apply(&mut document, change)
                {
                    return refuse(Code::BadRequest, format!("changes[{i}]: {why}"));
                }
            }
            let text = match document {
                None => None,
                Some(document) => match data::render(&document) {
                    Some(text) => Some(text),
                    None => {
                        let message = format!("{doc} would be too large or nested too deep");
                        return refuse(Code::BadRequest, message);
                    }
                },
            };
            files.push(FileVersion {
                doc: doc.clone(),
                text,
                write: true,
            });
        }
        // The disk would say this too, but only after the edit is in the log.
        let in_folder = |file: &str, folder: &str| {
            let start = file.get(..folder.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(folder))
                && file[folder.len()..].starts_with('/')
        };
        if docs.iter().any(|a| docs.iter().any(|b| in_folder(a, b))) {
            return refuse(
                Code::BadRequest,
                "one document of the edit is the folder of another",
            );
        }
        Ok(files)
    }

    fn check_claims(&self, id: &SessionId, writes: &BTreeSet<Path>) -> Result<(), Refusal> {
        let blocks = |held: &&Held| {
            let claim = &held.claim;
            let hit = |path: &Path| claim.what.iter().any(|what| what.matches(path));
            claim.exclusive && held.from.as_ref() != Some(id) && writes.iter().any(hit)
        };
        match self.state.claims.iter().find(blocks) {
            Some(held) => refuse_claimed(&held.claim),
            None => Ok(()),
        }
    }

    pub(crate) fn claim(
        &mut self,
        id: &SessionId,
        what: &NonEmpty<Pattern>,
        why: &Text,
        exclusive: bool,
    ) -> Result<Reply, Refusal> {
        check_text(why)?;
        check_count(what.len())?;
        for pattern in &**what {
            self.may_write(id, pattern.as_str())?;
        }
        let agent = &self.sessions[id].session.agent;
        let mine = self.state.claims.iter().map(|held| &held.claim);
        let mine = mine.filter(|claim| claim.agent == *agent);
        // Each edit and each inbox looks at all of them.
        if mine.map(|claim| claim.what.len()).sum::<usize>() + what.len() > MAX_ITEMS {
            return refuse(
                Code::BadRequest,
                format!("an agent claims at most {MAX_ITEMS} patterns at once. Release some first"),
            );
        }
        let overlaps = |held: &&Held| {
            let hit = |theirs: &Pattern| what.iter().any(|ours| ours.overlaps(theirs));
            held.from.as_ref() != Some(id) && held.claim.what.iter().any(hit)
        };
        let shared = self.state.claims.iter().filter(overlaps);
        let shared_with: Vec<_> = shared.map(|held| held.claim.clone()).collect();
        if let Some(claim) = shared_with.iter().find(|claim| claim.exclusive) {
            return refuse_claimed(claim);
        }
        let claim = Claim {
            id: ClaimId(self.new_id()?),
            agent: self.sessions[id].session.agent.clone(),
            what: what.to_vec(),
            why: untrusted(why),
            exclusive,
        };
        let reply = Reply::Claimed {
            claim: claim.id.clone(),
            shared_with,
        };
        let by = self.sessions[id].author();
        self.commit(New::by(id, by, Event::Claimed { claim }))?;
        Ok(reply)
    }

    pub(crate) fn release(&mut self, id: &SessionId, claim: ClaimId) -> Result<Reply, Refusal> {
        let held = self.state.claims.iter().find(|held| held.claim.id == claim);
        match held {
            None => return refuse(Code::NotFound, "there is no such claim any more"),
            Some(held) if held.from.as_ref() != Some(id) => {
                return refuse(Code::NotAllowed, "another session holds this claim");
            }
            Some(_) => {}
        }
        let by = self.sessions[id].author();
        self.commit(New::by(id, by, Event::Released { claim }))?;
        Ok(Reply::Done)
    }
}

fn refuse_claimed<T>(claim: &Claim) -> Result<T, Refusal> {
    let message = format!(
        "{} holds an exclusive claim there. Ask that agent, or wait until it is released",
        claim.agent
    );
    refuse(Code::Claimed, message)
}
