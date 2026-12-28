//! Reading and changing documents, and claims on them.

use std::collections::{BTreeMap, BTreeSet};

use kepler_protocol::{
    ClaimId, Document, NonEmpty, Path, Pattern, Revision, SessionId, Text, WorkspaceId,
    edit::{Change, Conflict, Edit, Outcome},
    hub::{Claim, Clash, Code, Event, Link, Read, Refusal, Reply},
};
use serde_json::Value;

use crate::{
    Hub, MAX_ITEMS, check_count, check_text, data,
    disk::Kind,
    files::New,
    names, refuse,
    state::{Changed, Held, is_private, untrusted},
    unsupported,
    versions::{Content, FileVersion, Known, Stored},
    workspace::{Step, Workspace, holds},
};

/// The most documents in one reply.
const MAX_DOCUMENTS: usize = 10_000;

/// Whether an entry that has no valid name sits where the pattern could match it. Such an entry
/// can't equal a name in the pattern, so only `*` and `**` reach it. The walk only enters a folder
/// whose names the pattern matches.
fn could_hold(pattern: &Pattern, folder: &str, name: &str, kind: Kind) -> bool {
    let depth = if folder.is_empty() {
        0
    } else {
        folder.split('/').count()
    };
    let parts: Vec<&str> = pattern.as_str().split('/').collect();
    // Only a file with the name of a data format can be a playtest.
    let file = kind != Kind::Folder && data::has_data_name(name);
    let folder = kind != Kind::File;
    let is_last = depth + 1 == parts.len();
    match parts.get(depth) {
        _ if parts.iter().take(depth).any(|part| *part == "**") => file || folder,
        Some(&"**") => file || folder,
        Some(&"*") => file && is_last || folder && !is_last,
        _ => false,
    }
}

/// Whether the pattern could match something below this folder. Not with a pattern `{folder}/**`:
/// that can be too long for a pattern while the folder's name is still valid.
fn reaches(pattern: &Pattern, folder: &Path) -> bool {
    let mut parts = pattern.as_str().split('/');
    for name in folder.doc().split('/') {
        match parts.next() {
            Some("**") => return true,
            Some(part) if part == "*" || part.eq_ignore_ascii_case(name) => {}
            _ => return false,
        }
    }
    parts.next().is_some()
}

/// The documents of some paths, each one once.
pub(crate) fn documents<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<String> {
    let docs = paths.into_iter().map(|path| path.doc());
    let docs: BTreeMap<_, _> = docs.map(|doc| (doc.to_ascii_lowercase(), doc)).collect();
    docs.into_values().map(Into::into).collect()
}

pub(crate) fn check_path(path: &Path) -> Result<(), Refusal> {
    if is_private(path.doc()) {
        return refuse(Code::NotAllowed, "`.kepler` belongs to the hub");
    }
    if !data::is_data(path) && !data::is_text(path) {
        return refuse(
            Code::NotAllowed,
            "this hub only reads and writes `.json`, `.yaml` and `.yml` documents, and `.md` and \
             `.txt` text files, yet",
        );
    }
    if data::is_text(path) && !path.pointer().is_empty() {
        return refuse(
            Code::BadRequest,
            "a text file has no values inside. Read and write it whole, without `#`",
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

/// Refuses a change that doesn't fit the kind of its document.
fn check_change(change: &Change) -> Result<(), Refusal> {
    let is_text = data::is_text(change.path());
    match change {
        Change::SetFile { .. } => {
            refuse(Code::BadRequest, "`setFile` is for files that aren't data")
        }
        Change::SetText { .. } if !is_text => refuse(
            Code::BadRequest,
            "`setText` is for `.md` and `.txt` files. Use `set` for data",
        ),
        Change::SetText { text, .. } if text.len() > data::MAX_TEXT => refuse(
            Code::BadRequest,
            format!("a text file has at most {} KiB", data::MAX_TEXT >> 10),
        ),
        Change::Set { .. } | Change::Insert { .. } if is_text => refuse(
            Code::BadRequest,
            "a text file has no values inside. Use `setText` with the whole text",
        ),
        _ => Ok(()),
    }
}

/// The text of a document with a new value. `None` if it is gone.
fn render(
    doc: &str,
    old: Option<&str>,
    document: Option<&Value>,
) -> Result<Option<String>, Refusal> {
    let text = document.map(|document| data::render(doc, old, document));
    let text = text.transpose();
    text.or_else(|why| {
        refuse(
            Code::BadRequest,
            format!("the hub can't write {doc}: {why}"),
        )
    })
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
    pub(crate) fn may_write(&self, id: &SessionId, wanted: &str) -> Result<(), Refusal> {
        let member = self.member(&self.sessions[id].session.agent);
        let writes = member.map_or(&[][..], |member| &member.writes);
        if !is_private(wanted) && writes.iter().any(|allowed| covers(allowed, wanted)) {
            return Ok(());
        }
        let message = format!("this agent may not write {wanted}. Ask the owner to allow it");
        refuse(Code::NotAllowed, message)
    }

    /// A document as it is now, or as a workspace has it. Each answer about a workspace comes from
    /// here, so that they fit together.
    pub(crate) fn document(
        &self,
        doc: &str,
        workspace: Option<&Workspace>,
    ) -> Result<Option<Value>, Refusal> {
        let text = self.content(doc, workspace)?;
        let mut document = text.and_then(|text| data::parse(doc, &text));
        for change in workspace.iter().flat_map(|w| w.changes_in(doc)) {
            // They fit when they came in, and nothing that they touch changed since.
            let _ = data::apply(&mut document, change);
        }
        Ok(document)
    }

    /// What a document holds now, or what the changes of a workspace go on top of.
    fn content(&self, doc: &str, workspace: Option<&Workspace>) -> Result<Content, Refusal> {
        // Now is the newest revision too.
        let revision = workspace.map_or(self.state.revision, |workspace| workspace.base);
        self.state.at_or_first(&*self.disk, doc, revision)
    }

    /// The same as text, with the very bytes that a submit would write.
    pub(crate) fn text(
        &self,
        doc: &str,
        workspace: Option<&Workspace>,
    ) -> Result<Option<String>, Refusal> {
        let old = self.content(doc, workspace)?;
        let old = old.as_ref().map(|text| text.as_str());
        if workspace.is_none_or(|workspace| workspace.changes_in(doc).next().is_none()) {
            return Ok(old.map(Into::into));
        }
        render(doc, old, self.document(doc, workspace)?.as_ref())
    }

    /// The values now or in a workspace, in the order of `paths`. `None` if they are too large for
    /// one reply. One value alone never is.
    pub(crate) fn values(
        &self,
        paths: &[Path],
        workspace: Option<&Workspace>,
    ) -> Result<Option<Vec<Option<Value>>>, Refusal> {
        let mut values = vec![None; paths.len()];
        let mut room = data::MAX_BYTES;
        for doc in documents(paths) {
            let Some(document) = self.document(&doc, workspace)? else {
                continue;
            };
            for (path, value) in paths.iter().zip(&mut values) {
                if path.doc().eq_ignore_ascii_case(&doc)
                    && let Some(found) = document.pointer(path.pointer())
                {
                    if paths.len() > 1 && !data::fits(found, &mut room) {
                        return Ok(None);
                    }
                    *value = Some(found.clone());
                }
            }
        }
        Ok(Some(values))
    }

    pub(crate) fn read(
        &mut self,
        id: &SessionId,
        paths: &NonEmpty<Path>,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        check_count(paths.len())?;
        paths.iter().try_for_each(check_path)?;
        self.sync(&documents(paths.iter()), false)?;
        let workspace = match workspace {
            Some(workspace) => {
                self.catch_up(id, workspace)?;
                Some(self.workspace(id, workspace)?)
            }
            None => None,
        };
        let revision = workspace.map_or(self.state.revision, |workspace| workspace.base);
        let paths = &self.resolve_paths(paths, workspace)?;
        let Some(values) = self.values(paths, workspace)? else {
            return refuse(
                Code::BadRequest,
                "these values are too large for one reply. Read fewer at once",
            );
        };
        let values = paths.iter().cloned().zip(values);
        let values = values.map(|(path, value)| Read { path, value }).collect();
        self.remember(id, paths.iter().cloned());
        Ok(Reply::Values { revision, values })
    }

    /// A whole text file, now or in a workspace.
    pub(crate) fn read_text(
        &mut self,
        id: &SessionId,
        document: &Document,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        let path = document.path();
        check_path(path)?;
        if !data::is_text(path) {
            return refuse(
                Code::BadRequest,
                "`readText` is for `.md` and `.txt` files. Use `read` for data",
            );
        }
        self.sync(&documents([path]), false)?;
        let workspace = match workspace {
            Some(workspace) => {
                self.catch_up(id, workspace)?;
                Some(self.workspace(id, workspace)?)
            }
            None => None,
        };
        let revision = workspace.map_or(self.state.revision, |workspace| workspace.base);
        let text = match self.document(path.doc(), workspace)? {
            Some(Value::String(text)) => Some(text),
            None => None,
            Some(_) => return refuse(Code::Internal, "a text file holds something else"),
        };
        self.remember(id, [path.clone()]);
        Ok(Reply::Text { revision, text })
    }

    /// Later changes to these paths go into the session's inbox.
    pub(crate) fn remember(&mut self, id: &SessionId, paths: impl IntoIterator<Item = Path>) {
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
        // A name means the element that had it at that revision.
        let whole = Path::parse(path.doc()).or_else(|e| refuse(Code::Internal, e.to_string()))?;
        let path = &match self.state.value(&*self.disk, &whole, revision)? {
            Known::Value(document) => names::resolve(Some(&document), path)?,
            _ => path.clone(),
        };
        match self.state.value(&*self.disk, path, revision)? {
            Known::Value(value) => Ok(value),
            Known::Unseen => refuse(
                Code::NotFound,
                "the hub didn't know that document yet at that revision. Use a newer one",
            ),
            Known::NoValue | Known::NoDocument => {
                refuse(Code::NotFound, "there was no such value at that revision")
            }
        }
    }

    pub(crate) fn list(
        &mut self,
        id: &SessionId,
        pattern: &Pattern,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        let is_wanted = |path: &Path| !is_private(path.doc()) && pattern.matches(path);
        let workspace = match workspace {
            Some(workspace) => {
                let known = self.state.names().filter_map(|name| Path::parse(name).ok());
                let known: Vec<_> = known.filter(is_wanted).map(|p| p.doc().into()).collect();
                // One that somebody is repairing must not hide the others.
                self.sync(&known, true)?;
                self.catch_up(id, workspace)?;
                Some(self.workspace(id, workspace)?)
            }
            None => None,
        };
        Ok(Reply::Documents {
            revision: workspace.map_or(self.state.revision, |workspace| workspace.base),
            documents: self.matching(pattern, workspace)?,
        })
    }

    /// The documents that are there now or in a workspace. The hub may not know them yet.
    pub(crate) fn matching(
        &self,
        pattern: &Pattern,
        workspace: Option<&Workspace>,
    ) -> Result<Vec<Path>, Refusal> {
        self.walk(pattern, workspace, false)
    }

    /// The playtests in the project. A file that could be one but that the hub can't read is an
    /// error, and not passed over: a playtest that doesn't run lets a broken game merge.
    pub(crate) fn playtests(&self, pattern: &Pattern) -> Result<Vec<Path>, Refusal> {
        self.walk(pattern, None, true)
    }

    fn walk(
        &self,
        pattern: &Pattern,
        workspace: Option<&Workspace>,
        strict: bool,
    ) -> Result<Vec<Path>, Refusal> {
        let is_wanted = |path: &Path| !is_private(path.doc()) && pattern.matches(path);
        let mut documents = Vec::new();
        if workspace.is_some() {
            // The disk has the project as it is now. A workspace can be behind it.
            let known = self.state.names().filter_map(|name| Path::parse(name).ok());
            for path in known.filter(is_wanted) {
                if self.document(path.doc(), workspace)?.is_some() {
                    documents.push(path);
                }
            }
        }
        // Nobody changed what the hub never saw, so it is the same everywhere.
        let is_known = |path: &Path| workspace.is_some() && self.state.latest(path.doc()).is_some();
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
                let path = match Path::parse(&name) {
                    Ok(path) => path,
                    Err(bad) if strict && could_hold(pattern, &folder, &name, kind) => {
                        return refuse(
                            Code::BadRequest,
                            format!("`{name}` can't run: {}. Rename it", bad.reason),
                        );
                    }
                    Err(_) => continue,
                };
                let is_below = || reaches(pattern, &path);
                match kind {
                    _ if is_private(&name) => {}
                    Kind::Other if strict && (pattern.matches(&path) || is_below()) => {
                        return refuse(
                            Code::BadRequest,
                            format!(
                                "`{name}` is a link or another special file, so it can't run. \
                                 The hub doesn't follow links. Put the file there instead"
                            ),
                        );
                    }
                    Kind::File if pattern.matches(&path) && !is_known(&path) => {
                        documents.push(path);
                    }
                    Kind::Folder if is_below() => {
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
        Ok(documents)
    }

    pub(crate) fn edit(
        &mut self,
        id: &SessionId,
        edit: &Edit,
        workspace: Option<&WorkspaceId>,
    ) -> Result<Reply, Refusal> {
        if let Some(workspace) = workspace {
            self.workspace(id, workspace)?;
        }
        check_text(&edit.why)?;
        self.check_links(&edit.links)?;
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
            if matches!(change, Change::SetText { .. }) {
                return unsupported();
            }
            check_path(change.path())?;
            self.may_write(id, change.path().doc())?;
            check_change(change)?;
        }

        // From here on, the hub knows what is really in the files.
        let paths = edit
            .reads
            .iter()
            .chain(edit.changes.iter().map(Change::path));
        self.sync(&documents(paths), false)?;
        let edit = &self.resolve_edit(id, edit, workspace)?;
        let writes: BTreeSet<Path> = edit.changes.iter().map(Change::writes).collect();
        let touched: BTreeSet<Path> = edit.reads.iter().chain(&writes).cloned().collect();
        self.check_claims(id, &writes)?;
        self.remember(id, touched.iter().cloned());

        if let Some(workspace) = workspace {
            return self.edit_workspace(id, workspace, edit, touched);
        }
        let changed = self.state.changed_since(edit.base, touched);
        if !changed.is_empty() {
            return self.conflict(id, (edit.base, None, false), changed);
        }

        let docs = documents(edit.changes.iter().map(Change::path));
        let files = self.changed_files(&docs, &[], &edit.changes)?;
        let revision = Revision(self.state.revision.0 + 1);
        let merged = Event::Merged {
            revision,
            paths: writes.into_iter().map(Into::into).collect(),
            why: untrusted(&edit.why),
            links: edit.links.clone(),
            workspace: None,
        };
        self.commit(New {
            files,
            ..New::by(id, self.sessions[id].author(), merged)
        })?;
        Ok(Reply::Edited {
            outcome: Outcome::Applied { revision },
        })
    }

    /// Adds an edit to a workspace, on top of the newest revision.
    ///
    /// The workspace moves there with it. So this also needs an answer to what others changed under
    /// the edits before: this edit has to touch each such path, which says that its author saw the
    /// new value. A whole document stands for all paths in it. If the workspace had changed that very
    /// place, this edit takes over from there.
    fn edit_workspace(
        &mut self,
        id: &SessionId,
        name: &WorkspaceId,
        edit: &Edit,
        touched: BTreeSet<Path>,
    ) -> Result<Reply, Refusal> {
        let workspace = self.workspace(id, name)?;
        let is_seen = |path: &Path| touched.iter().any(|touched| holds(touched, path));
        let (seen, unseen) = workspace.touched.iter().cloned().partition(is_seen);
        let mut changed = self.state.changed_since(edit.base, touched.clone());
        changed.extend(self.state.changed_since(workspace.base, unseen));
        if !changed.is_empty() {
            return self.conflict(id, (edit.base, Some(name), false), changed);
        }
        let settles = !self.state.changed_since(workspace.base, seen).is_empty();
        let writes = workspace.changes.iter().map(Change::writes).collect();
        let (dropped, kept) = workspace.without(&self.state.changed_since(workspace.base, writes));
        workspace.check_room(&kept, &edit.changes, &touched, settles)?;
        // Tells now what a submit would refuse.
        self.changed_files(
            &documents(edit.changes.iter().map(Change::path)),
            &kept,
            &edit.changes,
        )?;
        let (revision, time) = (self.state.revision, self.host.now());
        self.commit(New {
            workspace: Some(Step::Edited {
                workspace: name.clone(),
                time,
                base: revision,
                touched: touched.into_iter().collect(),
                dropped,
                changes: edit.changes.to_vec(),
                why: untrusted(&edit.why),
                links: edit.links.clone(),
            }),
            ..New::default()
        })?;
        Ok(Reply::Edited {
            outcome: Outcome::Applied { revision },
        })
    }

    /// Merges a workspace as one edit. If it conflicts, it stays as it is.
    pub(crate) fn submit(
        &mut self,
        id: &SessionId,
        name: &WorkspaceId,
        why: &Text,
        links: &[Link],
    ) -> Result<Reply, Refusal> {
        self.check_links(links)?;
        match self.merge_of(id, name, why, links)? {
            Ok(merge) => {
                self.commit(merge)?;
                let revision = self.state.revision;
                Ok(Reply::Edited {
                    outcome: Outcome::Applied { revision },
                })
            }
            Err(conflict) => Ok(conflict),
        }
    }

    /// What a submit would put into the log now, or the reply with its conflicts. Somebody checked
    /// the links already.
    pub(crate) fn merge_of(
        &mut self,
        id: &SessionId,
        name: &WorkspaceId,
        why: &Text,
        links: &[Link],
    ) -> Result<Result<New, Reply>, Refusal> {
        check_text(why)?;
        let docs = documents(&self.workspace(id, name)?.touched);
        self.sync(&docs, false)?;
        let workspace = self.workspace(id, name)?;
        if workspace.changes.is_empty() {
            return refuse(
                Code::BadRequest,
                "this workspace has no changes. Discard it if you don't need it",
            );
        }
        let docs = documents(workspace.changes.iter().map(Change::path));
        // The owner may have changed the rules since the edits.
        docs.iter().try_for_each(|doc| self.may_write(id, doc))?;
        let writes: BTreeSet<Path> = workspace.changes.iter().map(Change::writes).collect();
        self.check_claims(id, &writes)?;
        let touched = workspace.touched.clone();
        let base = workspace.base;
        let changed = self.state.changed_since(base, touched);
        if !changed.is_empty() {
            return self
                .conflict(id, (base, Some(name), true), changed)
                .map(Err);
        }
        let files = self.changed_files(&docs, &workspace.changes, &[])?;
        let revision = Revision(self.state.revision.0 + 1);
        let merged = Event::Merged {
            revision,
            paths: writes.into_iter().map(Into::into).collect(),
            why: untrusted(why),
            links: links.to_vec(),
            workspace: Some(name.clone()),
        };
        Ok(Ok(New {
            files,
            // In the same line of the log, so there is never one without the other.
            workspace: Some(Step::Ended {
                workspace: name.clone(),
            }),
            ..New::by(id, self.sessions[id].author(), merged)
        }))
    }

    /// A session's own edits count too. It may have sent two at once, both from the same value.
    ///
    /// The log keeps it, with the base that the author saw, its workspace and whether it was a
    /// submit, so that an audit can count conflicts later.
    pub(crate) fn conflict(
        &mut self,
        id: &SessionId,
        (base, workspace, submit): (Revision, Option<&WorkspaceId>, bool),
        changed: BTreeMap<Path, Changed>,
    ) -> Result<Reply, Refusal> {
        let clashes = changed
            .iter()
            .map(|(path, Changed { revision, by })| Clash {
                path: path.clone().into(),
                revision: *revision,
                by: by.clone(),
            });
        let conflicted = Event::Conflicted {
            workspace: workspace.cloned(),
            submit,
            base,
            revision: self.state.revision,
            clashes: clashes.collect(),
        };
        self.commit(New::by(id, self.sessions[id].author(), conflicted))?;
        let paths: Vec<_> = changed.keys().cloned().collect();
        // Some of the conflicts would look like all of them.
        let Some(values) = self.values(&paths, None)? else {
            let now = self.state.revision.0;
            let message = format!(
                "the edit conflicts, and the new values are too large for one reply. Read them in \
                 parts, and edit less at once. To settle this in a workspace, send an edit with \
                 base {now} that has each document it read or changed in `reads`"
            );
            return refuse(Code::BadRequest, message);
        };
        let conflict = |((path, Changed { revision, by }), now)| Conflict {
            path,
            now,
            revision,
            by,
        };
        Ok(Reply::Edited {
            outcome: Outcome::Conflict {
                revision: self.state.revision,
                conflicts: changed.into_iter().zip(values).map(conflict).collect(),
            },
        })
    }

    /// Applies changes to some documents in order, first the `kept` ones of a workspace. Nothing is
    /// written yet.
    pub(crate) fn changed_files(
        &self,
        docs: &[String],
        kept: &[Change],
        changes: &[Change],
    ) -> Result<Vec<FileVersion>, Refusal> {
        let mut files = Vec::new();
        for doc in docs {
            let mut document = self.document(doc, None)?;
            for change in kept {
                if change.path().doc().eq_ignore_ascii_case(doc)
                    && data::apply(&mut document, change).is_err()
                {
                    let message = format!(
                        "what this workspace changed in {doc} doesn't fit any more. Read the \
                         project itself, discard the workspace and start a new one"
                    );
                    return refuse(Code::BadRequest, message);
                }
            }
            for (i, change) in changes.iter().enumerate() {
                if change.path().doc().eq_ignore_ascii_case(doc)
                    && let Err(why) = data::apply(&mut document, change)
                {
                    return refuse(Code::BadRequest, format!("changes[{i}]: {why}"));
                }
            }
            let old = self.state.latest(doc).flatten();
            files.push(FileVersion {
                doc: doc.clone(),
                text: Stored::Whole(render(doc, old, document.as_ref())?),
                write: true,
            });
        }
        // The disk would say this too, but only after the edit is in the log.
        let in_folder = |file: &str, folder: &str| {
            let start = file.get(..folder.len());
            start.is_some_and(|start| start.eq_ignore_ascii_case(folder))
                && file[folder.len()..].starts_with('/')
        };
        let all = documents(kept.iter().chain(changes).map(Change::path));
        if docs.iter().any(|a| {
            let clash = |b: &String| in_folder(a, b) || in_folder(b, a);
            all.iter().any(clash)
        }) {
            return refuse(
                Code::BadRequest,
                "one document of the edit is the folder of another",
            );
        }
        Ok(files)
    }

    pub(crate) fn check_claims(
        &self,
        id: &SessionId,
        writes: &BTreeSet<Path>,
    ) -> Result<(), Refusal> {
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
