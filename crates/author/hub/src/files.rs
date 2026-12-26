//! Writes the log and the project's files, and notices what others changed there.

use kepler_protocol::{
    AgentId, DecisionId, Revision, Sequence, SessionId,
    hub::{Author, Code, Entry, Event, Refusal, Task, TaskState, Untrusted},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    DECISIONS, Hub, LOG, TASKS, data,
    disk::{Blocked, LOCAL, Listed, locate, locate_folder, make_folders, sync_names},
    is_id, is_name, refuse,
    state::{FileVersion, Pending, Record, outside},
};

const HEADER: &[u8] = b"{\"keplerLog\":1}\n";
/// How much of a document the hub reads. One byte more than allowed shows that it is too large.
const READ: usize = data::MAX_BYTES + 1;

/// Something to put into the log.
#[derive(Default)]
pub(crate) struct New {
    pub entries: Vec<(Option<Author>, Event)>,
    pub files: Vec<FileVersion>,
    pub readers: Vec<AgentId>,
    pub from: Option<SessionId>,
    /// Now if there is none.
    pub time: Option<u64>,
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

fn disk<T>(result: std::io::Result<T>) -> Result<T, Refusal> {
    result.or_else(|e| {
        let message = format!("the hub can't use the project's files: {e}");
        refuse(Code::Internal, message)
    })
}

impl Hub {
    pub(crate) fn load(&mut self) -> Result<(), Refusal> {
        let damaged = |line: usize| {
            let message = format!(
                "line {line} of {LOG} is damaged. Repair it, or move the file away to start a new \
                 log. Tasks and decisions stay"
            );
            refuse(Code::Internal, message)
        };
        let bytes = match locate(&*self.disk, &mut Listed::default(), LOG) {
            Ok((_, false)) => vec![],
            // The hub never writes this name. Where case counts, it would start a second log.
            Ok((name, true)) if name != LOG => {
                let message = format!("{name} must be named {LOG}. Rename it by hand");
                return refuse(Code::Internal, message);
            }
            // The log has no limit: it grows with the project.
            Ok((name, true)) => disk(self.disk.read(&name, usize::MAX))?.unwrap_or_default(),
            Err(Blocked::Disk(e)) => return disk(Err(e)),
            Err(Blocked::File(why)) => return refuse(Code::Internal, format!("{LOG}: {why}")),
        };
        // What comes after the last line end is half a line: the hub stopped while it wrote it.
        let length = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.log_length = length as u64;
        self.torn = length < bytes.len();
        if length == 0 {
            if !HEADER.starts_with(&bytes) {
                return damaged(1);
            }
            return self.append(HEADER);
        }
        let Some(lines) = bytes[..length].strip_prefix(HEADER) else {
            return damaged(1);
        };
        let lines = lines.split_inclusive(|b| *b == b'\n');
        for (i, line) in lines.enumerate() {
            let Some(record) = read_record(line) else {
                return damaged(i + 2);
            };
            let next = self.state.end().0 + 1;
            let mut numbers = record.entries.iter().zip(next..);
            if !numbers.all(|(entry, number)| entry.sequence.0 == number) {
                return damaged(i + 2);
            }
            if record.done {
                self.pending.clear();
            }
            self.pending.extend(self.state.apply(record, None));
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

    fn append_record(&mut self, record: &Record) -> Result<(), Refusal> {
        let mut line = match serde_json::to_vec(record) {
            Ok(line) => line,
            Err(e) => return disk(Err(e.into())),
        };
        line.push(b'\n');
        self.append(&line)
    }

    /// Makes something happen. Once this returns `Ok`, it did, also if the hub stops now.
    pub(crate) fn commit(&mut self, new: New) -> Result<(), Refusal> {
        self.finish()?;
        let time = match new.time {
            Some(time) => time,
            None => self.host.now(),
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
                    time,
                    by,
                    event,
                })
                .collect(),
            files: new.files,
            readers: new.readers,
            done: false,
        };
        self.append_record(&record)?;
        self.pending = self.state.apply(record, new.from.as_ref());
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
                    let is = |text: &Option<String>| {
                        now.as_deref() == text.as_deref().map(str::as_bytes)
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
        let text = String::from_utf8(bytes).ok();
        match text.filter(|text| data::parse(text).is_some()) {
            Some(text) => Ok((name, Some(text))),
            // Maybe somebody is in the middle of a merge.
            None => refuse(
                Code::BadRequest,
                format!("{doc} isn't valid JSON, or has a key twice. Repair the file by hand"),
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
            if known == Some(&text) {
                continue;
            }
            if let Some(old) = known {
                let value = |text: &Option<String>| text.as_deref().and_then(data::parse);
                let (old, new) = (value(old), value(&text));
                paths.extend(data::differences(&name, old.as_ref(), new.as_ref()));
            }
            files.push(FileVersion {
                doc: name,
                text,
                write: false,
            });
        }
        if files.is_empty() {
            return Ok(());
        }
        let mut entries = Vec::new();
        if !paths.is_empty() {
            let merged = Event::Merged {
                revision: Revision(self.state.revision.0 + 1),
                paths: paths.into_iter().map(Into::into).collect(),
                why: Untrusted {
                    untrusted_text: "Changed without the hub, by hand or with git".into(),
                },
            };
            entries.push((Some(outside()), merged));
        }
        self.commit(New {
            entries,
            files,
            ..New::default()
        })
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
                if self.state.latest(&doc) == Some(&text) {
                    continue;
                }
                let id = &doc[prefix.len()..doc.len() - ".json".len()];
                let mut new = match &text {
                    None if folder == TASKS => self.lost_task(id),
                    None => New::default(),
                    Some(_) if !is_id(id) => return broken_note(&doc),
                    Some(text) if folder == TASKS => self.found_task(id, read_note(&doc, text)?)?,
                    Some(text) => found_decision(&doc, id, read_note(&doc, text)?)?,
                };
                new.files = vec![FileVersion {
                    doc,
                    text,
                    write: false,
                }];
                self.commit(new)?;
            }
        }
        Ok(())
    }

    fn lost_task(&self, id: &str) -> New {
        let known = self.state.tasks.iter().find(|task| task.id.0 == id);
        let open = known.filter(|t| !matches!(t.state, TaskState::Done | TaskState::Dropped));
        let dropped = open.map(|task| {
            let (task, state) = (task.id.clone(), TaskState::Dropped);
            (None, Event::TaskUpdated { task, state })
        });
        New {
            entries: dropped.into_iter().collect(),
            ..New::default()
        }
    }

    fn found_task(&self, id: &str, task: Task) -> Result<New, Refusal> {
        let taken_well = match &task.state {
            TaskState::Taken(agent) => is_name(agent),
            _ => true,
        };
        if task.id.0 != id || !is_name(&task.by) || !taken_well {
            return broken_note(&format!("{TASKS}/{id}.json"));
        }
        let known = self.state.tasks.iter().find(|known| known.id == task.id);
        let entry = match known {
            Some(known) if *known == task => None,
            Some(known)
                if (Task {
                    state: task.state.clone(),
                    ..known.clone()
                }) == task =>
            {
                let (task, state) = (task.id, task.state);
                Some((None, Event::TaskUpdated { task, state }))
            }
            _ => Some((Some(outside()), Event::TaskAdded { task })),
        };
        Ok(New {
            entries: entry.into_iter().collect(),
            ..New::default()
        })
    }
}

/// Reads a line of the log. Lines from protocol version 1 still read: their merged paths are bare
/// and their decisions have no id. The log keeps them as they are, and new lines follow them.
fn read_record(line: &[u8]) -> Option<Record> {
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

fn found_decision(doc: &str, id: &str, decision: Decision) -> Result<New, Refusal> {
    if decision.id != id || !is_name(&decision.by.agent) {
        return broken_note(doc);
    }
    let Decision {
        id,
        time,
        by,
        title,
        why,
    } = decision;
    Ok(New {
        entries: vec![(
            Some(by),
            Event::Decided {
                decision: DecisionId(id),
                title,
                why,
            },
        )],
        time: Some(time),
        ..New::default()
    })
}
