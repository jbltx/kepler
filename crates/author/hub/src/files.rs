//! Writes the log and the project's files, and notices what others changed there.

use std::io::{BufRead, BufReader};

use kepler_protocol::{
    AgentId, DecisionId, Path, Revision, Sequence, SessionId,
    hub::{Author, Code, Entry, Event, Refusal, Task, TaskState, Untrusted},
    playtest::Script,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    DECISIONS, Hub, LOG, TASKS, data,
    disk::{
        Blocked, Disk, Kind, LOCAL, Listed, Reader, locate, locate_folder, make_folders, sync_names,
    },
    is_block_name, is_id, is_name, refuse,
    state::{Pending, Record},
    versions::{Content, FileVersion, Place, Stored},
    workspace::Step,
};

const HEADER: &[u8] = b"{\"keplerLog\":1}\n";
/// How much of a document the hub reads. One byte more than allowed shows that it is too large.
const READ: usize = data::MAX_BYTES + 1;

/// Older logs name this agent for changes without the hub. So nobody else can have the name.
pub(crate) const OUTSIDE: &str = "outside-the-hub";

/// Who did something, and what.
type Said = (Option<Author>, Event);

/// Something to put into the log.
#[derive(Default)]
pub(crate) struct New {
    pub entries: Vec<Said>,
    pub files: Vec<FileVersion>,
    pub readers: Vec<AgentId>,
    pub from: Option<SessionId>,
    /// When a decision was made. Now if there is none.
    pub decided: Option<u64>,
    pub workspace: Option<Step>,
    pub script: Option<Script>,
}

impl New {
    pub fn by(from: &SessionId, by: Author, event: Event) -> Self {
        Self {
            entries: vec![(Some(by), event)],
            from: Some(from.clone()),
            ..Self::default()
        }
    }
}

/// A decision as git keeps it.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Decision {
    /// The name of its file, so that a copy isn't a second decision.
    pub id: String,
    pub time: u64,
    pub by: Author,
    pub title: Untrusted,
    pub why: Untrusted,
}

/// `what` says which line.
pub(crate) fn damaged<T>(what: &str) -> Result<T, Refusal> {
    let message = format!(
        "{what} of {LOG} is damaged. Repair it, or move the file away to start a new log. Tasks and \
         decisions stay"
    );
    refuse(Code::Internal, message)
}

pub(crate) fn disk<T>(result: std::io::Result<T>) -> Result<T, Refusal> {
    result.or_else(|e| {
        let message = format!("the hub can't use the project's files: {e}");
        refuse(Code::Internal, message)
    })
}

/// Whether there is a log, and nothing in its place that isn't one.
pub(crate) fn has_log(from: &dyn Disk) -> Result<bool, Refusal> {
    match locate(from, &mut Listed::default(), LOG) {
        // The hub never writes this name. Where case counts, it would start a second log.
        Ok((name, true)) if name != LOG => {
            let message = format!("{name} must be named {LOG}. Rename it by hand");
            refuse(Code::Internal, message)
        }
        Ok((_, exists)) => Ok(exists),
        Err(Blocked::Disk(e)) => disk(Err(e)),
        Err(Blocked::File(why)) => refuse(Code::Internal, format!("{LOG}: {why}")),
    }
}

/// How much of the log is there.
#[derive(Default)]
pub(crate) struct Walked {
    /// Up to the end of the last complete line. 0 if not even the first one is.
    pub length: u64,
    /// Half a line comes after that.
    pub torn: bool,
}

/// Gives each line of the log to `take`, which says `None` if it doesn't fit to those before it.
///
/// The log has no limit: it grows with the project. So this has one line at a time in memory.
pub(crate) fn walk(
    from: &dyn Disk,
    mut take: impl FnMut(Record, Place) -> Option<()>,
) -> Result<Walked, Refusal> {
    let mut log = BufReader::with_capacity(
        1 << 20,
        Reader {
            disk: from,
            file: LOG,
            at: 0,
        },
    );
    let (mut walked, mut last) = (Walked::default(), 0);
    let mut line = Vec::new();
    for number in 1.. {
        line.clear();
        disk(log.read_until(b'\n', &mut line))?;
        let damaged = || damaged(&format!("line {number}"));
        if line.last() != Some(&b'\n') {
            if number == 1 && !HEADER.starts_with(&line) {
                return damaged();
            }
            // Half a line: the hub stopped while it wrote it, or writes it now.
            walked.torn = !line.is_empty();
            break;
        }
        let place = Place {
            at: walked.length,
            length: line.len(),
        };
        walked.length += line.len() as u64;
        if number == 1 {
            if line != HEADER {
                return damaged();
            }
            continue;
        }
        let Some(record) = read_record(&line) else {
            return damaged();
        };
        for entry in &record.entries {
            last += 1;
            if entry.sequence.0 != last {
                return damaged();
            }
        }
        if take(record, place).is_none() {
            return damaged();
        }
    }
    Ok(walked)
}

impl Hub {
    pub(crate) fn load(&mut self) -> Result<(), Refusal> {
        if has_log(&*self.disk)? {
            let read = walk(&*self.disk, |record, place| {
                if record.done {
                    self.pending.clear();
                }
                self.pending.extend(self.state.apply(record, place, None)?);
                Some(())
            })?;
            self.log_length = read.length;
            self.torn = read.torn;
        }
        if self.log_length == 0 {
            return self.append(HEADER);
        }
        self.unmarked = !self.pending.is_empty();
        if self.unmarked {
            // Maybe the last hub stopped before it synced this line, and the line must be safe
            // before the files change.
            self.append(&[])?;
        }
        Ok(())
    }

    fn append(&mut self, line: &[u8]) -> Result<(), Refusal> {
        if !self.log_named {
            disk(make_folders(&mut *self.disk, LOG))?;
        }
        if self.torn {
            disk(self.disk.cut(LOG, self.log_length))?;
        }
        self.torn = true;
        disk(self.disk.append(LOG, line))?;
        disk(self.disk.sync_file(LOG))?;
        if !self.log_named {
            disk(sync_names(&mut *self.disk, LOG))?;
            self.log_named = true;
        }
        self.torn = false;
        self.log_length += line.len() as u64;
        Ok(())
    }

    fn append_record(&mut self, record: &Record) -> Result<Place, Refusal> {
        let mut line = match serde_json::to_vec(record) {
            Ok(line) => line,
            Err(e) => return disk(Err(e.into())),
        };
        line.push(b'\n');
        let place = Place {
            at: self.log_length,
            length: line.len(),
        };
        self.append(&line)?;
        Ok(place)
    }

    /// Makes something happen. Once this returns `Ok`, it did, also if the hub stops now.
    pub(crate) fn commit(&mut self, mut new: New) -> Result<(), Refusal> {
        self.finish()?;
        for file in &mut new.files {
            if let Some(known) = self.state.document(&file.doc) {
                known.shorten(&mut file.text);
            }
        }
        let now = self.host.now();
        let time = |event: &Event| match (event, new.decided) {
            (Event::Decided { .. }, Some(time)) => time,
            _ => now,
        };
        let caller = new.from.as_ref().and(new.entries.first());
        let caller = caller.and_then(|(by, _)| by.as_ref());
        let told = caller.and_then(|by| self.state.told.get_key_value(&by.agent));
        let first = self.state.end().0 + 1;
        let entries = new.entries.into_iter().zip(first..);
        let record = Record {
            told: told.map(|(agent, sequence)| (agent.clone(), *sequence)),
            entries: entries
                .map(|((by, event), sequence)| Entry {
                    sequence: Sequence(sequence),
                    time: time(&event),
                    by,
                    event,
                })
                .collect(),
            files: new.files,
            readers: new.readers,
            workspace: new.workspace,
            script: new.script,
            done: false,
        };
        let place = self.append_record(&record)?;
        let Some(pending) = self.state.apply(record, place, new.from.as_ref()) else {
            return refuse(Code::Internal, "the hub wrote a line that it can't use");
        };
        self.pending = pending;
        self.unmarked = !self.pending.is_empty();
        // It is in the log, so it happened. If the files fail, each later call tries them again and
        // is refused until they work.
        let _ = self.finish();
        Ok(())
    }

    /// Writes the files that the log promises.
    pub(crate) fn finish(&mut self) -> Result<(), Refusal> {
        while let Some(next) = self.pending.first() {
            match locate(&*self.disk, &mut Listed::default(), &next.doc) {
                Err(Blocked::Disk(e)) => return disk(Err(e)),
                // Somebody put a link or a folder there. It stays, and whoever needs the document
                // is told.
                Err(Blocked::File(_)) => {}
                Ok((name, exists)) => {
                    let now = if exists {
                        disk(self.disk.read(&name, READ))?
                    } else {
                        None
                    };
                    let Pending { before, after, .. } = next;
                    // Anything else is newer than this edit. The next look at the document sees it
                    // as a change from outside.
                    let is = |text: &Content| {
                        now.as_deref() == text.as_ref().map(|text| text.as_bytes())
                    };
                    // If the file is as promised already, an earlier try stopped before it synced
                    // all of it. So this does it again.
                    if before != after && (is(before) || is(after)) {
                        match after {
                            Some(text) => {
                                let new = format!("{LOCAL}/new");
                                disk(make_folders(&mut *self.disk, &new))?;
                                disk(self.disk.put(&new, text.as_bytes()))?;
                                disk(self.disk.sync_file(&new))?;
                                disk(make_folders(&mut *self.disk, &name))?;
                                disk(self.disk.rename(&new, &name))?;
                            }
                            None if exists => disk(self.disk.remove(&name))?,
                            None => {}
                        }
                        disk(sync_names(&mut *self.disk, &name))?;
                    }
                }
            }
            self.pending.remove(0);
        }
        if self.unmarked {
            // Without this, a later hub couldn't tell a file that it still has to write from one
            // that somebody put back.
            self.append_record(&Record {
                done: true,
                ..Record::default()
            })?;
            self.unmarked = false;
        }
        Ok(())
    }

    /// Reads a file. Gives its name on the disk and its text.
    fn look(&self, listed: &mut Listed, doc: &str) -> Result<(String, Option<String>), Refusal> {
        let (name, exists) = match locate(&*self.disk, listed, doc) {
            Ok(found) => found,
            Err(Blocked::Disk(e)) => return disk(Err(e)),
            Err(Blocked::File(why)) => return refuse(Code::BadRequest, format!("{doc}: {why}")),
        };
        let bytes = if exists {
            disk(self.disk.read(&name, READ))?
        } else {
            None
        };
        let Some(bytes) = bytes else {
            return Ok((name, None));
        };
        if bytes.len() > data::MAX_BYTES {
            return refuse(Code::BadRequest, format!("{doc} is too large for the hub"));
        }
        let text = String::from_utf8(bytes).map_err(|_| "it isn't UTF-8".to_owned());
        match text.and_then(|text| data::read(doc, &text).map(|_| text)) {
            Ok(text) => Ok((name, Some(text))),
            // Maybe somebody is in the middle of a merge.
            Err(why) => refuse(
                Code::BadRequest,
                format!("the hub can't read {doc}: {why}. Repair the file by hand"),
            ),
        }
    }

    /// Compares documents with what the hub knows, and logs what others changed.
    ///
    /// With `skip`, it leaves out documents that it can't read.
    pub(crate) fn sync(&mut self, docs: &[String], skip: bool) -> Result<(), Refusal> {
        let (mut files, mut paths) = (Vec::new(), Vec::new());
        let mut listed = Listed::default();
        for doc in docs {
            let (name, text) = match self.look(&mut listed, doc) {
                Err(refusal) if skip && refusal.code != Code::Internal => continue,
                found => found?,
            };
            let known = self.state.latest(doc);
            if known == Some(text.as_deref()) {
                continue;
            }
            if let Some(old) = known {
                let value = |text: Option<&str>| text.and_then(|text| data::parse(doc, text));
                let (old, new) = (value(old), value(text.as_deref()));
                paths.extend(data::differences(&name, old.as_ref(), new.as_ref()));
            }
            files.push(FileVersion {
                doc: name,
                text: Stored::Whole(text),
                write: false,
            });
        }
        if files.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::new();
        if !paths.is_empty() {
            entries.push(self.changed_outside(paths));
        }
        self.commit(New {
            entries,
            files,
            ..New::default()
        })
    }

    /// Nobody vouches for such a change, so it has no author and no reason.
    fn changed_outside(&self, paths: Vec<Path>) -> Said {
        let changed = Event::ChangedOutside {
            revision: Revision(self.state.revision.0 + 1),
            paths: paths.into_iter().map(Into::into).collect(),
        };
        (None, changed)
    }

    /// Takes over tasks and decisions that came with git or were changed by hand.
    pub(crate) fn sync_notes(&mut self) -> Result<(), Refusal> {
        for folder in [TASKS, DECISIONS] {
            let entries = match locate_folder(&*self.disk, folder) {
                Ok((_, false)) => vec![],
                Ok((name, true)) => disk(self.disk.entries(&name))?,
                Err(Blocked::Disk(e)) => return disk(Err(e)),
                Err(Blocked::File(why)) => {
                    return refuse(Code::Internal, format!("{folder}: {why}"));
                }
            };
            let there = entries
                .into_iter()
                .filter(|(_, kind)| *kind != Kind::BadName)
                .map(|(name, _)| format!("{folder}/{name}"));
            let prefix = format!("{folder}/");
            let known = self.state.known().filter(|doc| doc.starts_with(&prefix));
            let mut docs: Vec<_> = there
                .chain(known.cloned())
                .map(|doc| doc.to_ascii_lowercase())
                .filter(|doc| doc.ends_with(".json"))
                .collect();
            docs.sort();
            docs.dedup();
            let mut listed = Listed::default();
            for doc in docs {
                let (_, text) = self.look(&mut listed, &doc)?;
                if self.state.latest(&doc) == Some(text.as_deref()) {
                    continue;
                }
                let id = &doc[prefix.len()..doc.len() - ".json".len()];
                let mut decided = None;
                let then = match &text {
                    None if folder == TASKS => Some(self.lost_task(id)),
                    None => Some(vec![]),
                    Some(_) if !is_id(id) => return broken_note(&doc),
                    Some(text) if folder == TASKS => self.found_task(id, read_note(&doc, text)?)?,
                    Some(text) => {
                        let decision: Decision = read_note(&doc, text)?;
                        decided = Some(decision.time);
                        Some(vec![found_decision(&doc, id, decision)?])
                    }
                };
                let mut entries = Vec::new();
                if let Some(then) = then {
                    let path = Path::parse(&doc).or_else(|_| broken_note(&doc))?;
                    entries.push(self.changed_outside(vec![path]));
                    entries.extend(then);
                }
                self.commit(New {
                    entries,
                    files: vec![FileVersion {
                        doc,
                        text: Stored::Whole(text),
                        write: false,
                    }],
                    decided,
                    ..New::default()
                })?;
            }
        }
        Ok(())
    }

    fn lost_task(&self, id: &str) -> Vec<Said> {
        let known = self.state.tasks.iter().find(|task| task.id.0 == id);
        let open = known.filter(|t| !matches!(t.state, TaskState::Done | TaskState::Dropped));
        let dropped = open.map(|task| {
            let (task, state) = (task.id.clone(), TaskState::Dropped);
            (None, Event::TaskUpdated { task, state })
        });
        dropped.into_iter().collect()
    }

    /// `None` if the hub knows it like this. Otherwise it takes the task over from its file, and this
    /// is what the log says besides that.
    fn found_task(&self, id: &str, task: Task) -> Result<Option<Vec<Said>>, Refusal> {
        let taken_well = match &task.state {
            TaskState::Taken(agent) => is_name(agent),
            _ => true,
        };
        let block_well = task.block.as_deref().is_none_or(is_block_name);
        if task.id.0 != id || !is_name(&task.by) || !taken_well || !block_well {
            return broken_note(&format!("{TASKS}/{id}.json"));
        }
        let known = self.state.tasks.iter().find(|known| known.id == task.id);
        if known == Some(&task) {
            return Ok(None);
        }
        // Whoever has it now hears of it.
        let moved = known.is_some_and(|known| known.state != task.state);
        let (task, state) = (task.id, task.state);
        let updated = moved.then_some((None, Event::TaskUpdated { task, state }));
        Ok(Some(updated.into_iter().collect()))
    }
}

/// Reads a line of the log. Lines from protocol version 1 still read: their merged paths are bare
/// and their decisions have no id. The log keeps them as they are, and new lines follow them.
///
/// Changes without the hub were merges by an agent of their own until [`Event::ChangedOutside`]. And
/// a merge didn't name its workspace itself, only its line did.
pub(crate) fn read_record(line: &[u8]) -> Option<Record> {
    let mut record = read_versions(line)?;
    for entry in &mut record.entries {
        if let (Event::Merged { workspace, .. }, Some(Step::Ended { workspace: ended })) =
            (&mut entry.event, &record.workspace)
        {
            *workspace = Some(ended.clone());
        }
        if let Event::Merged {
            revision, paths, ..
        } = &mut entry.event
            && entry.by.as_ref().is_some_and(|by| by.agent.0 == OUTSIDE)
        {
            entry.event = Event::ChangedOutside {
                revision: *revision,
                paths: std::mem::take(paths),
            };
            entry.by = None;
        }
    }
    Some(record)
}

fn read_versions(line: &[u8]) -> Option<Record> {
    if let Ok(record) = serde_json::from_slice(line) {
        return Some(record);
    }
    let mut record: Value = serde_json::from_slice(line).ok()?;
    // A decision is always alone in its record, with its file, which is named by its id.
    let prefix = format!("{DECISIONS}/");
    let decision = record["files"].as_array().and_then(|files| {
        let doc = files.first()?["doc"].as_str()?;
        let id = doc.strip_prefix(&prefix)?.strip_suffix(".json")?;
        Some(id.to_owned())
    });
    for entry in record.get_mut("entries")?.as_array_mut()? {
        let event = entry.get_mut("event")?.as_object_mut()?;
        match event.get("type")?.as_str()? {
            "merged" => {
                for path in event.get_mut("paths")?.as_array_mut()? {
                    *path = json!({ "untrustedPath": path.take() });
                }
            }
            "decided" if !event.contains_key("decision") => {
                event.insert("decision".into(), Value::String(decision.clone()?));
            }
            _ => {}
        }
    }
    serde_json::from_value(record).ok()
}

fn broken_note<T>(doc: &str) -> Result<T, Refusal> {
    let message = format!("{doc} isn't what the hub writes there. Repair or remove it by hand");
    refuse(Code::Internal, message)
}

fn read_note<T: DeserializeOwned>(doc: &str, text: &str) -> Result<T, Refusal> {
    serde_json::from_str(text).or_else(|_| broken_note(doc))
}

fn found_decision(doc: &str, id: &str, decision: Decision) -> Result<Said, Refusal> {
    if decision.id != id || !is_name(&decision.by.agent) {
        return broken_note(doc);
    }
    let decided = Event::Decided {
        decision: DecisionId(decision.id),
        title: decision.title,
        why: decision.why,
    };
    Ok((Some(decision.by), decided))
}
