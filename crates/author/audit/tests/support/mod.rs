//! A hub's log, written line by line as a hub writes it, in a temporary project.
#![allow(dead_code)] // each test file uses a part of it

use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering::SeqCst},
};

use kepler_hub::Past;
use kepler_protocol::{Path, Revision, Sequence};
use serde_json::{Value, json};

pub const LOG: &str = ".kepler/local/log.jsonl";
/// 2026-12-27 13:20 UTC.
pub const START: u64 = 1_798_377_600_000;

pub fn path(text: &str) -> Path {
    Path::parse(text).unwrap()
}

pub fn untrusted(text: &str) -> Value {
    json!({ "untrustedText": text })
}

pub fn hash(digit: char) -> Value {
    json!(digit.to_string().repeat(64))
}

pub struct Project {
    pub root: PathBuf,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Project {
    pub fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("audit-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst));
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(".kepler/local")).unwrap();
        Self { root }
    }

    pub fn write(&self, log: &Log) {
        let lines: Vec<String> = log.lines.iter().map(Value::to_string).collect();
        fs::write(self.root.join(LOG), lines.join("\n") + "\n").unwrap();
    }

    pub fn past(&self) -> Past {
        Past::open(&self.root).unwrap()
    }
}

/// Builds the lines of a log. Each method returns the sequence of its entry, if it has one.
pub struct Log {
    lines: Vec<Value>,
    sequence: u64,
    pub time: u64,
    pub revision: u64,
    docs: BTreeMap<String, Value>,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            lines: vec![json!({ "keplerLog": 1 })],
            sequence: 0,
            time: START,
            revision: 0,
            docs: BTreeMap::new(),
        }
    }
}

fn text(document: &Value) -> String {
    serde_json::to_string_pretty(document).unwrap() + "\n"
}

impl Log {
    pub fn pass(&mut self, seconds: u64) {
        self.time += seconds * 1000;
    }

    fn entry(&mut self, by: Option<(&str, &str)>, event: Value) -> Value {
        self.sequence += 1;
        let by = by.map(|(agent, role)| json!({ "agent": agent, "role": role }));
        json!({ "sequence": self.sequence, "time": self.time, "by": by, "event": event })
    }

    /// The hub reads a document for the first time.
    pub fn found(&mut self, doc: &str, document: Value) {
        let file = json!({ "doc": doc, "text": text(&document), "write": false });
        self.lines.push(json!({ "files": [file] }));
        self.docs.insert(doc.into(), document);
    }

    /// An entry by an author.
    pub fn add(&mut self, agent: &str, event: Value) -> Sequence {
        self.add_as(agent, "author", event)
    }

    pub fn add_as(&mut self, agent: &str, role: &str, event: Value) -> Sequence {
        let entry = self.entry(Some((agent, role)), event);
        self.lines.push(json!({ "entries": [entry] }));
        Sequence(self.sequence)
    }

    /// Applies changes to the documents, and returns their new files.
    fn apply(&mut self, changes: &[(&str, Value)]) -> Vec<Value> {
        let mut docs = BTreeMap::new();
        for (at, value) in changes {
            let at = path(at);
            let document = self.docs.get_mut(at.doc()).unwrap();
            *document.pointer_mut(at.pointer()).unwrap() = value.clone();
            docs.insert(at.doc().to_string(), text(document));
        }
        let files = docs.into_iter();
        let files = files.map(|(doc, text)| json!({ "doc": doc, "text": text, "write": true }));
        files.collect()
    }

    fn paths(changes: &[(&str, Value)]) -> Vec<Value> {
        let paths = changes.iter().map(|(at, _)| json!({ "untrustedPath": at }));
        paths.collect()
    }

    /// An edit of the project, or the submit of a workspace.
    pub fn merge(
        &mut self,
        agent: &str,
        changes: &[(&str, Value)],
        why: &str,
        links: Value,
        workspace: Option<&str>,
    ) -> Sequence {
        self.revision += 1;
        let merged = json!({
            "type": "merged",
            "revision": self.revision,
            "paths": Self::paths(changes),
            "why": untrusted(why),
            "links": links,
            "workspace": workspace,
        });
        let entry = self.entry(Some((agent, "author")), merged);
        let mut line = json!({ "entries": [entry], "files": self.apply(changes) });
        if let Some(workspace) = workspace {
            line["workspace"] = json!({ "do": "ended", "workspace": workspace });
        }
        self.lines.push(line);
        self.lines.push(json!({ "done": true }));
        Sequence(self.sequence)
    }

    /// Somebody changed files without the hub.
    pub fn outside(&mut self, changes: &[(&str, Value)]) -> Sequence {
        self.revision += 1;
        let event = json!({
            "type": "changedOutside",
            "revision": self.revision,
            "paths": Self::paths(changes),
        });
        let entry = self.entry(None, event);
        let line = json!({ "entries": [entry], "files": self.apply(changes) });
        self.lines.push(line);
        Sequence(self.sequence)
    }

    pub fn fork(&mut self, workspace: &str, agent: &str) {
        self.lines.push(json!({ "workspace": {
            "do": "forked", "workspace": workspace, "time": self.time, "agent": agent,
            "base": self.revision,
        } }));
    }

    pub fn edit_in(&mut self, workspace: &str, changes: &[(&str, Value)], why: &str, links: Value) {
        let touched: Vec<&str> = changes.iter().map(|(at, _)| *at).collect();
        let changes: Vec<Value> = changes
            .iter()
            .map(|(at, value)| json!({ "do": "set", "path": at, "value": value }))
            .collect();
        self.lines.push(json!({ "workspace": {
            "do": "edited", "workspace": workspace, "time": self.time, "base": self.revision,
            "touched": touched, "changes": changes, "why": untrusted(why), "links": links,
        } }));
    }

    pub fn discard(&mut self, workspace: &str) {
        self.lines
            .push(json!({ "workspace": { "do": "ended", "workspace": workspace } }));
    }

    /// A playtest ended. `failure` is its message, if it failed.
    pub fn played(
        &mut self,
        agent: &str,
        document: Option<&str>,
        workspace: Option<&str>,
        failure: Option<&str>,
    ) -> Sequence {
        let failure =
            failure.map(|message| json!({ "step": 2, "tick": 0, "message": untrusted(message) }));
        let event = json!({
            "type": "played",
            "scene": "Arena",
            "document": document.map(|doc| json!({ "untrustedPath": doc })),
            "script": hash('a'),
            "content": hash('b'),
            "revision": self.revision,
            "workspace": workspace,
            "seed": "0000000000000000",
            "ticks": 378,
            "hash": "00000000000000ff",
            "failure": failure,
            "reused": false,
            "replay": null,
        });
        self.add(agent, event)
    }

    /// A playtest that crashed.
    pub fn crashed(&mut self, agent: &str, workspace: Option<&str>) -> Sequence {
        let event = json!({
            "type": "unfinished",
            "scene": "Arena",
            "document": null,
            "script": hash('a'),
            "content": hash('c'),
            "revision": self.revision,
            "workspace": workspace,
            "seed": "0000000000000000",
            "why": { "type": "crashed" },
        });
        self.add(agent, event)
    }

    pub fn said(
        &mut self,
        agent: &str,
        to: &str,
        thread: &str,
        message: &str,
        links: Value,
    ) -> Sequence {
        let event = json!({
            "type": "said", "thread": thread, "to": { "agent": to },
            "message": untrusted(message), "links": links,
        });
        self.add(agent, event)
    }

    pub fn revision(&self) -> Revision {
        Revision(self.revision)
    }
}
