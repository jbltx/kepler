//! The hub stops at each write, and the next one goes on.

mod support;

use std::{
    collections::BTreeMap,
    io,
    sync::{Arc, Mutex, MutexGuard},
};

use kepler_hub::{Disk, Hub, Kind};
use kepler_protocol::{
    Revision, Sequence,
    hub::{Brief, Code, Entry, Event, Reply, Request},
};
use serde_json::{Value, json};
use support::{Agent, Clock, LOG, agent, edit, path, remove, set, text, try_open};

type Files = BTreeMap<String, Vec<u8>>;

/// What the disk does with the write that fails.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Nothing,
    Half,
    /// The write works, but the hub never knows.
    All,
}

/// A disk in memory. It fails at one write, and at everything after it until it is repaired.
#[derive(Clone)]
struct Memory {
    files: Arc<Mutex<Files>>,
    /// Writes until it fails.
    left: Arc<Mutex<Option<usize>>>,
    how: How,
}

impl Memory {
    fn new(files: Files, left: Option<usize>, how: How) -> Self {
        Self {
            files: Arc::new(Mutex::new(files)),
            left: Arc::new(Mutex::new(left)),
            how,
        }
    }

    fn files(&self) -> MutexGuard<'_, Files> {
        self.files.lock().unwrap()
    }

    fn failed(&self) -> bool {
        *self.left.lock().unwrap() == Some(0)
    }

    fn repair(&self) {
        *self.left.lock().unwrap() = None;
    }

    fn write(&self, half: impl FnOnce(&mut Files), all: impl FnOnce(&mut Files)) -> io::Result<()> {
        let broken = Err(io::Error::other("the disk is gone"));
        if self.failed() {
            return broken;
        }
        let mut left = self.left.lock().unwrap();
        *left = left.map(|left| left - 1);
        if *left != Some(0) {
            all(&mut self.files());
            return Ok(());
        }
        match self.how {
            How::Nothing => {}
            How::Half => half(&mut self.files()),
            How::All => all(&mut self.files()),
        }
        broken
    }
}

impl Disk for Memory {
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
        if self.failed() {
            return Err(io::Error::other("the disk is gone"));
        }
        let mut found = BTreeMap::new();
        for name in self.files().keys() {
            let below = match folder {
                "" => Some(name.as_str()),
                _ => name.strip_prefix(folder).and_then(|n| n.strip_prefix('/')),
            };
            match below.map(|below| below.split_once('/').ok_or(below)) {
                Some(Ok((folder, _))) => found.insert(folder.to_string(), Kind::Folder),
                Some(Err(file)) => found.insert(file.to_string(), Kind::File),
                None => None,
            };
        }
        Ok(found.into_iter().collect())
    }

    fn read(&self, file: &str) -> io::Result<Option<Vec<u8>>> {
        if self.failed() {
            return Err(io::Error::other("the disk is gone"));
        }
        Ok(self.files().get(file).cloned())
    }

    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        let add = |bytes: &[u8]| {
            let (file, bytes) = (file.to_string(), bytes.to_vec());
            move |files: &mut Files| files.entry(file).or_default().extend(bytes)
        };
        self.write(add(&bytes[..bytes.len() / 2]), add(bytes))
    }

    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        let length = usize::try_from(length).unwrap();
        self.write(
            |_| {},
            |files| files.get_mut(file).unwrap().truncate(length),
        )
    }

    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        let half = bytes[..bytes.len() / 2].to_vec();
        self.write(
            |files| drop(files.insert(file.into(), half)),
            |files| drop(files.insert(file.into(), bytes.to_vec())),
        )
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.write(
            |_| {},
            |files| {
                let bytes = files.remove(from).unwrap();
                files.insert(to.into(), bytes);
            },
        )
    }

    fn remove(&mut self, file: &str) -> io::Result<()> {
        self.write(|_| {}, |files| drop(files.remove(file).unwrap()))
    }
}

fn start() -> Files {
    let file = |name: &str, text: &str| (name.to_string(), text.as_bytes().to_vec());
    Files::from([
        file("a.json", r#"{"x":1}"#),
        file("b.json", r#"{"x":1}"#),
        file("old.json", "{}"),
    ])
}

fn json_of(files: &Files, name: &str) -> Option<Value> {
    Some(serde_json::from_slice(files.get(name)?).unwrap())
}

fn log(hub: &mut Hub, agent: &mut Agent) -> Vec<Entry> {
    let all = Request::Log {
        after: Sequence(0),
        limit: 200.try_into().unwrap(),
    };
    match agent.call(hub, all) {
        Ok(Reply::Entries { entries, .. }) => entries,
        other => panic!("{other:?}"),
    }
}

/// What the hub said yes to before it stopped.
#[derive(Debug, Default)]
struct Answered {
    edited: bool,
    task: bool,
    decided: bool,
}

/// Each step needs several writes. The edit changes, creates and removes documents.
fn work(disk: Memory, clock: &Clock) -> Answered {
    let mut answered = Answered::default();
    let Ok(mut hub) = try_open(disk, clock) else {
        return answered;
    };
    let hub = &mut hub;
    let mut session = None;
    let mut ask = |request| {
        let (result, _) = support::call(hub, session.as_ref(), request);
        if let Ok(Reply::Opened { session: opened }) = &result {
            session = Some(opened.id.clone());
        }
        result.is_ok()
    };
    ask(support::open("ada", kepler_protocol::hub::Role::Author));
    let changes = vec![
        set("a.json#/x", json!(2)),
        set("b.json#/x", json!(2)),
        set("deep/new.json", json!({ "x": 2 })),
        remove("old.json"),
    ];
    answered.edited = ask(edit(Revision(0), &[], changes, "all or nothing"));
    answered.task = ask(Request::AddTask {
        title: text("a task"),
        done_when: text("done"),
    });
    answered.decided = ask(Request::Decide {
        title: text("a decision"),
        why: text("because"),
    });
    answered
}

/// Whatever happened, the project is whole and says what the hub said.
fn check(disk: &Memory, clock: &Clock, answered: &Answered, when: &str) {
    let mut hub = try_open(disk.clone(), clock).unwrap_or_else(|e| panic!("{when}: {e:?}"));
    let hub = &mut hub;
    let mut bob = Agent::join(hub, "bob");
    let brief: Brief = bob.brief(hub);

    let edited = brief.revision == Revision(1);
    assert!(edited || brief.revision == Revision(0), "{when}");
    assert!(edited || !answered.edited, "{when}: the edit is lost");
    let files = disk.files().clone();
    let x = Some(json!({ "x": if edited { 2 } else { 1 } }));
    assert_eq!(json_of(&files, "a.json"), x, "{when}");
    assert_eq!(json_of(&files, "b.json"), x, "{when}");
    assert_eq!(files.contains_key("deep/new.json"), edited, "{when}");
    assert_eq!(files.contains_key("old.json"), !edited, "{when}");

    assert!(!answered.task || brief.tasks.len() == 1, "{when}");
    assert!(!answered.decided || brief.decisions.len() == 1, "{when}");
    let in_folder = |folder: &str| files.keys().filter(|name| name.starts_with(folder)).count();
    assert_eq!(in_folder(".kepler/tasks/"), brief.tasks.len(), "{when}");
    assert_eq!(
        in_folder(".kepler/decisions/"),
        brief.decisions.len(),
        "{when}"
    );

    let entries = log(hub, &mut bob);
    assert!(entries.iter().zip(1..).all(|(e, n)| e.sequence.0 == n));
    // A crash must not look like somebody else's change.
    let authors = entries.iter().filter_map(|entry| entry.by.as_ref());
    assert!(
        authors
            .clone()
            .all(|by| by.agent != agent("outside-the-hub")),
        "{when}"
    );
    // Only bob is there now.
    let count = |want: fn(&Event) -> bool| entries.iter().filter(|e| want(&e.event)).count();
    assert_eq!(
        count(|e| matches!(e, Event::Opened { .. })),
        count(|e| matches!(e, Event::Closed)) + 1,
        "{when}"
    );
    // And work goes on.
    let next = edit(
        brief.revision,
        &[],
        vec![set("a.json#/x", json!(3))],
        "next",
    );
    bob.applied(hub, next);
    assert_eq!(json_of(&disk.files(), "a.json"), Some(json!({ "x": 3 })));
}

#[test]
fn a_hub_can_stop_at_any_write() {
    for how in [How::Nothing, How::Half, How::All] {
        let mut stops = 0;
        for first in 1.. {
            let clock = Clock::default();
            let disk = Memory::new(start(), Some(first), how);
            let answered = work(disk.clone(), &clock);
            if !disk.failed() {
                assert!(answered.edited && answered.task && answered.decided);
                break;
            }
            stops += 1;
            let left = disk.files().clone();

            // The next hub can stop too, while it cleans up.
            for second in 1.. {
                let disk = Memory::new(left.clone(), Some(second), how);
                let opened = try_open(disk.clone(), &clock).is_ok();
                let failed = disk.failed();
                disk.repair();
                let when = format!("{how:?} at write {first}, then at {second}");
                check(&disk, &clock, &answered, &when);
                if !failed {
                    assert!(opened, "{when}");
                    break;
                }
            }
        }
        // The log's header, then the lines and files of four calls.
        assert!(stops > 15, "only {stops} writes");
    }
}

/// The hub stopped before it wrote its files, and somebody else was faster than the next hub.
#[test]
fn an_unfinished_edit_leaves_newer_files_alone() {
    let mut seen = false;
    for stop in 1..20 {
        let clock = Clock::default();
        let disk = Memory::new(start(), Some(stop), How::Nothing);
        work(disk.clone(), &clock);
        let promised = disk.files().get(LOG).cloned().unwrap_or_default();
        let promised = String::from_utf8(promised).unwrap();
        let unwritten = json_of(&disk.files(), "a.json") == Some(json!({ "x": 1 }));
        if !promised.contains("all or nothing") || !unwritten {
            continue;
        }
        seen = true;
        disk.repair();
        disk.files()
            .insert("a.json".into(), br#"{"x":"by hand"}"#.to_vec());

        let hub = &mut try_open(disk.clone(), &clock).unwrap();
        let mut bob = Agent::join(hub, "bob");
        assert_eq!(
            bob.read(hub, "a.json#/x"),
            (Revision(2), Some(json!("by hand")))
        );
        assert_eq!(json_of(&disk.files(), "b.json"), Some(json!({ "x": 2 })));
        let (_, conflicts) = bob.conflicts(
            hub,
            edit(Revision(1), &[], vec![set("a.json#/x", json!(3))], "mine"),
        );
        assert_eq!(conflicts[0].by, agent("outside-the-hub"));
        assert_eq!(conflicts[0].path, path("a.json#/x"));
    }
    assert!(seen, "no stop hit the gap between the log and the files");
}

/// A finished edit isn't written again. Otherwise the hub would undo what git restored.
#[test]
fn a_file_that_somebody_put_back_stays() {
    let clock = Clock::default();
    let disk = Memory::new(start(), None, How::Nothing);
    {
        let hub = &mut try_open(disk.clone(), &clock).unwrap();
        let mut ada = Agent::join(hub, "ada");
        let change = vec![set("a.json#/x", json!(2))];
        ada.applied(hub, edit(Revision(0), &[], change, "last"));
    }
    let before = start().remove("a.json").unwrap();
    disk.files().insert("a.json".into(), before.clone());
    let hub = &mut try_open(disk.clone(), &clock).unwrap();
    let mut bob = Agent::join(hub, "bob");
    assert_eq!(bob.read(hub, "a.json#/x"), (Revision(2), Some(json!(1))));
    assert_eq!(disk.files()["a.json"], before);
}

/// A full disk isn't a crash: the same hub goes on once there is room.
#[test]
fn a_hub_goes_on_when_its_disk_does() {
    for how in [How::Nothing, How::Half] {
        for stop in 1.. {
            let clock = Clock::default();
            let disk = Memory::new(start(), None, how);
            let hub = &mut try_open(disk.clone(), &clock).unwrap();
            let mut ada = Agent::join(hub, "ada");
            ada.read(hub, "a.json");
            *disk.left.lock().unwrap() = Some(stop);
            let change = vec![set("a.json#/x", json!(2))];
            let applied = ada
                .call(hub, edit(Revision(0), &[], change, "an edit"))
                .is_ok();
            let failed = disk.failed();
            if failed {
                assert_eq!(ada.code(hub, Request::Brief {}), Code::Internal);
            }
            disk.repair();

            let x = if applied { 2 } else { 1 };
            let now = Revision(u64::from(applied));
            assert_eq!(ada.read(hub, "a.json#/x"), (now, Some(json!(x))));
            assert_eq!(json_of(&disk.files(), "a.json"), Some(json!({ "x": x })));
            // The log is whole: another hub can read it.
            let live = log(hub, &mut ada);
            let hub = &mut try_open(disk.clone(), &clock).unwrap();
            let mut bob = Agent::join(hub, "bob");
            let after = log(hub, &mut bob);
            assert_eq!(after[..live.len()], live[..]);
            if !failed {
                assert!(
                    stop > 4,
                    "an edit has the log, two steps for the file, and a mark"
                );
                break;
            }
        }
    }
}

#[test]
fn a_damaged_log_is_not_used() {
    let clock = Clock::default();
    let disk = Memory::new(start(), None, How::Nothing);
    work(disk.clone(), &clock);
    let good = disk.files()[LOG].clone();
    let lines: Vec<_> = good.split_inclusive(|b| *b == b'\n').collect();

    // One line is gone, one is broken, and one is from something else.
    let mut gone = lines.clone();
    gone.remove(1);
    let mut broken = lines.clone();
    broken[2] = b"{\n";
    let mut other = lines.clone();
    other[0] = b"{\"keplerLog\":2}\n";
    for bad in [gone, broken, other, vec![b"my notes"]] {
        let bad = bad.concat();
        disk.files().insert(LOG.into(), bad.clone());
        let refusal = try_open(disk.clone(), &clock).err().unwrap();
        assert!(refusal.message.contains(LOG), "{}", refusal.message);
        assert_eq!(disk.files()[LOG], bad, "it is left as it was");
    }
}
