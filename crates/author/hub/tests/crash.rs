//! The hub stops at each write, and the next one goes on.

mod support;

use std::{
    collections::BTreeMap,
    io::{self, Read as _},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicUsize, Ordering},
    },
};

use kepler_hub::{Disk, Hub, Kind};
use kepler_protocol::{
    Revision, Sequence, WorkspaceId,
    edit::ChangedBy,
    hub::{Brief, Code, Entry, Event, Reply, Request},
};
use serde_json::{Value, json};
use support::{Agent, Clock, LOG, edit, path, pattern, remove, set, text, try_open};

type Files = BTreeMap<String, Vec<u8>>;

/// What the disk does with the write that fails.
#[derive(Clone, Copy, Debug, PartialEq)]
enum How {
    Nothing,
    Half,
    /// The write works, but the hub never knows.
    All,
}

/// What a power cut takes.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Loss {
    /// There was none: only the hub stopped.
    Nothing,
    /// What is in files that weren't synced. All names stay.
    Contents,
    /// Also each name in a folder that wasn't synced since.
    All,
}

const LOSSES: [Loss; 3] = [Loss::Nothing, Loss::Contents, Loss::All];

/// What a file or folder holds now, and what it held at its last sync.
#[derive(Clone, Default)]
struct Synced<T> {
    now: T,
    kept: T,
}

#[derive(Clone)]
enum Node {
    File(Synced<Vec<u8>>),
    /// The places of its files and folders in [`Tree`], by name.
    Folder(Synced<BTreeMap<String, usize>>),
}

/// Files and folders. The first one is the project.
#[derive(Clone)]
struct Tree(Vec<Node>);

impl From<Files> for Tree {
    fn from(files: Files) -> Self {
        let mut tree = Self(vec![Node::Folder(Synced::default())]);
        for (name, bytes) in files {
            tree.write_by_hand(&name, &bytes);
        }
        tree
    }
}

impl Tree {
    fn find(&self, name: &str) -> Option<usize> {
        let mut parts = name.split('/').filter(|part| !part.is_empty());
        parts.try_fold(0, |at, part| match &self.0[at] {
            Node::Folder(names) => names.now.get(part).copied(),
            Node::File(_) => None,
        })
    }

    /// The names in the folder of a file, and the file's own name. Panics if there is no such
    /// folder, as the hub has to make it.
    fn folder_of<'a>(&mut self, file: &'a str) -> (&mut BTreeMap<String, usize>, &'a str) {
        let (folder, name) = file.rsplit_once('/').unwrap_or(("", file));
        let at = self.find(folder);
        match at.map(|at| &mut self.0[at]) {
            Some(Node::Folder(names)) => (&mut names.now, name),
            _ => panic!("{folder} isn't a folder"),
        }
    }

    fn add(&mut self, name: &str, node: Node) {
        self.0.push(node);
        let at = self.0.len() - 1;
        let (names, name) = self.folder_of(name);
        names.insert(name.into(), at);
    }

    fn make_folder(&mut self, folder: &str) {
        if self.find(folder).is_none() {
            self.add(folder, Node::Folder(Synced::default()));
        }
    }

    fn bytes(&mut self, file: &str) -> &mut Vec<u8> {
        if self.find(file).is_none() {
            self.add(file, Node::File(Synced::default()));
        }
        let at = self.find(file).unwrap();
        match &mut self.0[at] {
            Node::File(bytes) => &mut bytes.now,
            Node::Folder(_) => panic!("{file} is a folder"),
        }
    }

    /// A new file with an old name, not new bytes in the old file.
    fn put(&mut self, file: &str, bytes: &[u8]) {
        self.add(file, Node::File(Synced::default()));
        *self.bytes(file) = bytes.to_vec();
    }

    fn rename(&mut self, from: &str, to: &str) {
        let (names, name) = self.folder_of(from);
        let at = names.remove(name).unwrap();
        let (names, name) = self.folder_of(to);
        names.insert(name.into(), at);
    }

    fn sync(&mut self, name: &str) {
        match self.find(name).map(|at| &mut self.0[at]) {
            Some(Node::File(bytes)) => bytes.kept = bytes.now.clone(),
            Some(Node::Folder(names)) => names.kept = names.now.clone(),
            None => {}
        }
    }

    /// Somebody else writes a file, and a power cut doesn't take it.
    fn write_by_hand(&mut self, file: &str, bytes: &[u8]) {
        let folders: Vec<_> = file.match_indices('/').map(|(i, _)| &file[..i]).collect();
        for folder in &folders {
            self.make_folder(folder);
        }
        self.put(file, bytes);
        for name in [""].iter().chain(&folders).chain([&file]) {
            self.sync(name);
        }
    }

    fn cut_power(&mut self, loss: Loss) {
        for node in &mut self.0 {
            match node {
                Node::File(bytes) if loss != Loss::Nothing => bytes.now = bytes.kept.clone(),
                Node::Folder(names) if loss == Loss::All => names.now = names.kept.clone(),
                _ => {}
            }
        }
    }

    fn files(&self) -> Files {
        let mut files = Files::new();
        let mut folders = vec![(String::new(), 0)];
        while let Some((prefix, at)) = folders.pop() {
            match &self.0[at] {
                Node::File(bytes) => drop(files.insert(prefix, bytes.now.clone())),
                Node::Folder(names) => folders.extend(names.now.iter().map(|(name, at)| {
                    let slash = if prefix.is_empty() { "" } else { "/" };
                    (format!("{prefix}{slash}{name}"), *at)
                })),
            }
        }
        files
    }
}

/// A disk in memory, where case counts. It fails at one write or sync, and at everything after it
/// until it is repaired.
#[derive(Clone)]
struct Memory {
    tree: Arc<Mutex<Tree>>,
    /// Writes until it fails.
    left: Arc<Mutex<Option<usize>>>,
    how: How,
}

impl Memory {
    fn new(tree: impl Into<Tree>, left: Option<usize>, how: How) -> Self {
        Self {
            tree: Arc::new(Mutex::new(tree.into())),
            left: Arc::new(Mutex::new(left)),
            how,
        }
    }

    fn tree(&self) -> MutexGuard<'_, Tree> {
        self.tree.lock().unwrap()
    }

    fn files(&self) -> Files {
        self.tree().files()
    }

    fn failed(&self) -> bool {
        *self.left.lock().unwrap() == Some(0)
    }

    fn works(&self) -> io::Result<()> {
        if self.failed() {
            return Err(io::Error::other("the disk is gone"));
        }
        Ok(())
    }

    fn repair(&self) {
        *self.left.lock().unwrap() = None;
    }

    fn write(&self, half: impl FnOnce(&mut Tree), all: impl FnOnce(&mut Tree)) -> io::Result<()> {
        self.works()?;
        let mut left = self.left.lock().unwrap();
        *left = left.map(|left| left - 1);
        if *left != Some(0) {
            all(&mut self.tree());
            return Ok(());
        }
        match self.how {
            How::Nothing => {}
            How::Half => half(&mut self.tree()),
            How::All => all(&mut self.tree()),
        }
        Err(io::Error::other("the disk is gone"))
    }
}

impl Disk for Memory {
    fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
        self.works()?;
        let tree = self.tree();
        let Some(Node::Folder(names)) = tree.find(folder).map(|at| &tree.0[at]) else {
            return Ok(vec![]);
        };
        let kind = |at: usize| match tree.0[at] {
            Node::File(_) => Kind::File,
            Node::Folder(_) => Kind::Folder,
        };
        let entries = names.now.iter();
        Ok(entries
            .map(|(name, at)| (name.clone(), kind(*at)))
            .collect())
    }

    fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
        self.works()?;
        assert!(limit <= (4 << 20) + 1, "all of {file}");
        let tree = self.tree();
        Ok(match tree.find(file).map(|at| &tree.0[at]) {
            Some(Node::File(bytes)) => Some(bytes.now.iter().copied().take(limit).collect()),
            _ => None,
        })
    }

    fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize> {
        self.works()?;
        let tree = self.tree();
        let Some(Node::File(bytes)) = tree.find(file).map(|at| &tree.0[at]) else {
            return Err(io::ErrorKind::NotFound.into());
        };
        let from = usize::try_from(from).unwrap();
        bytes.now.get(from..).unwrap_or_default().read(into)
    }

    fn make_folder(&mut self, folder: &str) -> io::Result<()> {
        self.write(|_| {}, |tree| tree.make_folder(folder))
    }

    fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.write(
            |tree| tree.bytes(file).extend(&bytes[..bytes.len() / 2]),
            |tree| tree.bytes(file).extend(bytes),
        )
    }

    fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
        let length = usize::try_from(length).unwrap();
        self.write(|_| {}, |tree| tree.bytes(file).truncate(length))
    }

    fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
        self.write(
            |tree| tree.put(file, &bytes[..bytes.len() / 2]),
            |tree| tree.put(file, bytes),
        )
    }

    fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        self.write(|_| {}, |tree| tree.rename(from, to))
    }

    fn remove(&mut self, file: &str) -> io::Result<()> {
        self.write(
            |_| {},
            |tree| {
                let (names, name) = tree.folder_of(file);
                names.remove(name).unwrap();
            },
        )
    }

    fn sync_file(&mut self, file: &str) -> io::Result<()> {
        self.write(|_| {}, |tree| tree.sync(file))
    }

    fn sync_folder(&mut self, folder: &str) -> io::Result<()> {
        self.write(|_| {}, |tree| tree.sync(folder))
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
    let files = disk.files();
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
    let outside = |e: &Entry| matches!(e.event, Event::ChangedOutside { .. });
    assert!(!entries.iter().any(outside), "{when}");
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

/// The hub stops at each write and sync, or not at all. Then the power goes, or it doesn't.
#[test]
fn a_hub_can_stop_at_any_write() {
    std::thread::scope(|scope| {
        for how in [How::Nothing, How::Half, How::All] {
            scope.spawn(move || {
                let last = until_done(|first| {
                    let clock = Clock::default();
                    let disk = Memory::new(start(), Some(first), how);
                    let answered = work(disk.clone(), &clock);
                    std::thread::scope(|scope| {
                        for loss in LOSSES {
                            let mut left = disk.tree().clone();
                            left.cut_power(loss);
                            let when = format!("{how:?} at write {first}, lost {loss:?}");
                            let (clock, answered) = (&clock, &answered);
                            scope.spawn(move || stop_again(&left, how, clock, answered, &when));
                        }
                    });
                    let done = !disk.failed();
                    assert!(!done || answered.edited && answered.task && answered.decided);
                    done
                });
                // The log's header, then the lines and files of four calls.
                let stops = last - 1;
                assert!(stops > 15, "only {stops} writes");
            });
        }
    });
}

/// Runs `case` with 1, 2, 3… on several threads, as the cases don't depend on each other, until
/// one says it is done. Gives the first that is: each one before it ran.
fn until_done(case: impl Fn(usize) -> bool + Sync) -> usize {
    let next = AtomicUsize::new(1);
    let done = AtomicUsize::new(usize::MAX);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    if n > done.load(Ordering::Relaxed) {
                        break;
                    }
                    if case(n) {
                        done.fetch_min(n, Ordering::Relaxed);
                    }
                }
            });
        }
    });
    done.into_inner()
}

/// The next hub can stop too, while it cleans up.
fn stop_again(left: &Tree, how: How, clock: &Clock, answered: &Answered, when: &str) {
    for second in 1.. {
        let disk = Memory::new(left.clone(), Some(second), how);
        let opened = try_open(disk.clone(), clock).is_ok();
        let failed = disk.failed();
        for loss in LOSSES {
            let mut left = disk.tree().clone();
            left.cut_power(loss);
            let when = format!("{when}, then at {second}, lost {loss:?}");
            check(&Memory::new(left, None, how), clock, answered, &when);
        }
        if !failed {
            assert!(opened, "{when}");
            break;
        }
    }
}

/// The workspace is either merged and gone, or still there with its changes. Never both or neither.
#[test]
fn a_submit_happens_completely_or_not_at_all() {
    let mut kept = 0;
    for how in [How::Nothing, How::Half, How::All] {
        for stop in 1.. {
            let clock = Clock::default();
            let disk = Memory::new(start(), None, how);
            let workspace = {
                let hub = &mut try_open(disk.clone(), &clock).unwrap();
                let mut ada = Agent::join(hub, "ada");
                let Ok(Reply::Forked { workspace, .. }) = ada.call(hub, Request::Fork {}) else {
                    panic!()
                };
                let changes = vec![set("a.json#/x", json!(2)), set("new.json", json!(2))];
                let mut change = edit(Revision(0), &[], changes, "try");
                if let Request::Edit { workspace: to, .. } = &mut change {
                    *to = Some(workspace.clone());
                }
                ada.applied(hub, change);
                workspace
            };
            let submit = Request::Submit {
                workspace,
                why: text("a fork"),
                links: vec![],
            };
            let disk = Memory::new(disk.tree().clone(), Some(stop), how);
            let answered = try_open(disk.clone(), &clock).is_ok_and(|mut hub| {
                let open = support::open("ada", kepler_protocol::hub::Role::Author);
                let Ok(Reply::Opened { session }) = support::call(&mut hub, None, open).0 else {
                    return false;
                };
                support::call(&mut hub, Some(&session.id), submit.clone())
                    .0
                    .is_ok()
            });
            for loss in LOSSES {
                let mut left = disk.tree().clone();
                left.cut_power(loss);
                let left = Memory::new(left, None, how);
                let when = format!("{how:?} at write {stop}, lost {loss:?}");
                let hub = &mut try_open(left.clone(), &clock).unwrap();
                let mut ada = Agent::join(hub, "ada");
                let merged = ada.brief(hub).revision == Revision(1);
                assert!(merged || !answered, "{when}");
                let files = left.files();
                let x = json!({ "x": if merged { 2 } else { 1 } });
                assert_eq!(json_of(&files, "a.json"), Some(x), "{when}");
                assert_eq!(files.contains_key("new.json"), merged, "{when}");
                let again = ada.call(hub, submit.clone());
                assert_eq!(again.is_err(), merged, "{when}");
                assert_eq!(json_of(&left.files(), "new.json"), Some(json!(2)), "{when}");
                kept += usize::from(!merged);
            }
            if !disk.failed() {
                assert!(answered);
                break;
            }
        }
    }
    assert!(kept > 0, "no stop came before the submit");
}

/// The answer to a conflict is there completely or not at all, also in the hub that comes next.
#[test]
fn a_conflict_is_settled_completely_or_not_at_all() {
    let (mut before, mut after) = (0, 0);
    for how in [How::Nothing, How::Half, How::All] {
        for stop in 1.. {
            let clock = Clock::default();
            let disk = Memory::new(start(), None, how);
            let within = |name: &WorkspaceId, mut request| {
                match &mut request {
                    Request::Edit { workspace, .. }
                    | Request::Read { workspace, .. }
                    | Request::List { workspace, .. } => *workspace = Some(name.clone()),
                    other => panic!("{other:?}"),
                }
                request
            };
            let mine = {
                let hub = &mut try_open(disk.clone(), &clock).unwrap();
                let (mut ada, mut bob) = (Agent::join(hub, "ada"), Agent::join(hub, "bob"));
                let Ok(Reply::Forked { workspace, .. }) = ada.call(hub, Request::Fork {}) else {
                    panic!()
                };
                let changes = vec![set("a.json#/x", json!(2)), set("a.json#/y", json!(2))];
                let change = edit(Revision(0), &["b.json#/x"], changes, "try");
                ada.applied(hub, within(&workspace, change));
                let theirs = vec![
                    set("a.json#/x", json!(5)),
                    set("b.json#/x", json!(5)),
                    remove("old.json"),
                ];
                bob.applied(hub, edit(Revision(0), &[], theirs, "first"));
                workspace
            };
            // It names one place, and the whole of the other document.
            let changes = vec![set("a.json#/x", json!(6))];
            let settle = within(&mine, edit(Revision(1), &["b.json"], changes, "settle"));
            let disk = Memory::new(disk.tree().clone(), Some(stop), how);
            let answered = try_open(disk.clone(), &clock).is_ok_and(|mut hub| {
                let open = support::open("ada", kepler_protocol::hub::Role::Author);
                let Ok(Reply::Opened { session }) = support::call(&mut hub, None, open).0 else {
                    return false;
                };
                support::call(&mut hub, Some(&session.id), settle).0.is_ok()
            });
            for loss in LOSSES {
                let mut left = disk.tree().clone();
                left.cut_power(loss);
                let when = format!("{how:?} at write {stop}, lost {loss:?}");
                let left = Memory::new(left, None, how);
                let hub = &mut try_open(left.clone(), &clock).unwrap();
                let mut ada = Agent::join(hub, "ada");
                let read = Request::Read {
                    paths: vec![path("a.json")].try_into().unwrap(),
                    workspace: None,
                };
                let Ok(Reply::Values { revision, values }) = ada.call(hub, within(&mine, read))
                else {
                    panic!("{when}")
                };
                let settled = revision == Revision(1);
                assert!(settled || !answered, "{when}");
                let want = json!({ "x": if settled { 6 } else { 2 }, "y": 2 });
                assert_eq!(values[0].value, Some(want), "{when}");
                let list = Request::List {
                    documents: pattern("old.json"),
                    workspace: None,
                };
                let Ok(Reply::Documents { documents, .. }) = ada.call(hub, within(&mine, list))
                else {
                    panic!("{when}")
                };
                assert_eq!(documents.is_empty(), settled, "{when}");
                let submit = Request::Submit {
                    workspace: mine.clone(),
                    why: text("a fork"),
                    links: vec![],
                };
                if settled {
                    ada.applied(hub, submit);
                    let merged = json_of(&left.files(), "a.json");
                    assert_eq!(merged, Some(json!({ "x": 6, "y": 2 })), "{when}");
                    after += 1;
                } else {
                    assert_eq!(ada.conflicts(hub, submit).1.len(), 2, "{when}");
                    before += 1;
                }
            }
            if !disk.failed() {
                assert!(answered);
                break;
            }
        }
    }
    assert!(
        before > 0 && after > 3,
        "{before} before it, {after} after it"
    );
}

/// A document that is large enough to be logged as patches.
fn large() -> Files {
    let large = json!({ "text": "x".repeat(2000), "x": 0 }).to_string();
    Files::from([("a.json".into(), large.into_bytes())])
}

/// An old version is only in the log, and is made of several lines there.
#[test]
fn a_crash_leaves_all_versions_that_were_promised() {
    const EDITS: u64 = 4;
    for how in [How::Nothing, How::Half, How::All] {
        for stop in 1.. {
            let clock = Clock::default();
            let disk = Memory::new(large(), Some(stop), how);
            let mut answered = 0;
            if let Ok(mut hub) = try_open(disk.clone(), &clock) {
                let open = support::open("ada", kepler_protocol::hub::Role::Author);
                if let Ok(Reply::Opened { session }) = support::call(&mut hub, None, open).0 {
                    for x in 1..=EDITS {
                        let changes = vec![set("a.json#/x", json!(x))];
                        let change = edit(Revision(x - 1), &[], changes, "one more");
                        if support::call(&mut hub, Some(&session.id), change)
                            .0
                            .is_err()
                        {
                            break;
                        }
                        answered = x;
                    }
                }
            }
            for loss in LOSSES {
                let when = format!("{how:?} at write {stop}, lost {loss:?}");
                let mut left = disk.tree().clone();
                left.cut_power(loss);
                let left = Memory::new(left, None, how);
                let hub = &mut try_open(left.clone(), &clock).unwrap();
                let mut bob = Agent::join(hub, "bob");
                let Revision(now) = bob.brief(hub).revision;
                // One more can be in the log than the hub said yes to.
                assert!((answered..=answered + 1).contains(&now), "{when}: {now}");
                let changes = vec![set("a.json#/x", json!("last"))];
                bob.applied(hub, edit(Revision(now), &[], changes, "goes on"));
                let hub = &mut try_open(left.clone(), &clock).unwrap();
                let mut bob = Agent::join(hub, "bob");
                for x in 0..=now {
                    let found = bob.at(hub, "a.json#/x", x).unwrap();
                    assert_eq!(found, Some(json!(x)), "{when}");
                }
                let last = bob.at(hub, "a.json#/x", now + 1).unwrap();
                assert_eq!(last, Some(json!("last")), "{when}");
                let logged = left.files()[LOG].len();
                assert!(logged < 2 * 2000 + 4000, "{when}: {logged} are no patches");
            }
            if !disk.failed() {
                assert_eq!(answered, EDITS);
                break;
            }
        }
    }
}

/// The hub never makes up a version that isn't in the log as it was written.
#[test]
fn a_version_that_the_log_lost_is_refused() {
    let clock = Clock::default();
    let disk = Memory::new(large(), None, How::Nothing);
    let hub = &mut try_open(disk.clone(), &clock).unwrap();
    let mut ada = Agent::join(hub, "ada");
    for x in 1..=3 {
        let changes = vec![set("a.json#/x", json!(x))];
        ada.applied(hub, edit(Revision(x - 1), &[], changes, "one more"));
    }
    let good = disk.files()[LOG].clone();

    // Somebody cuts the log while the hub runs. The newest version is in memory.
    disk.tree().write_by_hand(LOG, &good[..100]);
    let refusal = ada.at(hub, "a.json#/x", 1).unwrap_err();
    assert_eq!(refusal.code, Code::Internal);
    assert_eq!(ada.at(hub, "a.json#/x", 3).unwrap(), Some(json!(3)));

    // A patch that doesn't fit stops the next hub.
    let text = String::from_utf8(good).unwrap();
    let at = text.rfind(r#""text":[{"at":"#).expect("a patch") + r#""text":[{"at":"#.len();
    let bad = format!("{}9{}", &text[..at], &text[at..]);
    disk.tree().write_by_hand(LOG, bad.as_bytes());
    let refusal = try_open(disk.clone(), &clock).err().unwrap();
    assert!(refusal.message.contains("damaged"), "{}", refusal.message);
    assert_eq!(disk.files()[LOG], bad.as_bytes(), "it is left as it was");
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
        disk.tree().write_by_hand("a.json", br#"{"x":"by hand"}"#);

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
        assert_eq!(conflicts[0].by, ChangedBy::Outside);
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
    disk.tree().write_by_hand("a.json", &before);
    let hub = &mut try_open(disk.clone(), &clock).unwrap();
    let mut bob = Agent::join(hub, "bob");
    assert_eq!(bob.read(hub, "a.json#/x"), (Revision(2), Some(json!(1))));
    assert_eq!(disk.files()["a.json"], before);
}

/// A full disk isn't a crash: the same hub goes on once there is room.
#[test]
fn a_hub_goes_on_when_its_disk_does() {
    for how in [How::Nothing, How::Half, How::All] {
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
            // Also after a power cut: what the hub tried twice is synced.
            disk.tree().cut_power(Loss::All);
            assert_eq!(json_of(&disk.files(), "a.json"), Some(json!({ "x": x })));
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
        disk.tree().write_by_hand(LOG, &bad);
        let refusal = try_open(disk.clone(), &clock).err().unwrap();
        assert!(refusal.message.contains(LOG), "{}", refusal.message);
        assert_eq!(disk.files()[LOG], bad, "it is left as it was");
    }
}

/// On a disk where case counts, the hub would write to a second log and never open again.
#[test]
fn a_log_with_another_name_is_not_used() {
    let clock = Clock::default();
    let disk = Memory::new(start(), None, How::Nothing);
    work(disk.clone(), &clock);
    let mut files = disk.files();
    let good = files.remove(LOG).unwrap();
    for name in [".kepler/local/Log.jsonl", ".kepler/Local/log.jsonl"] {
        let mut files = files.clone();
        files.retain(|file, _| !file.starts_with(".kepler/local/"));
        files.insert(name.into(), good.clone());
        let disk = Memory::new(files.clone(), None, How::Nothing);
        let refusal = try_open(disk.clone(), &clock).err().unwrap();
        assert!(refusal.message.contains(name), "{}", refusal.message);
        assert_eq!(disk.files(), files, "all is left as it was");

        disk.tree().write_by_hand(LOG, &good);
        let refusal = try_open(disk.clone(), &clock).err().unwrap();
        assert!(refusal.message.contains("differ only in case"));
    }
}

#[test]
fn notes_are_found_in_folders_of_any_case() {
    let clock = Clock::default();
    let disk = Memory::new(start(), None, How::Nothing);
    work(disk.clone(), &clock);
    // As it comes with git: without a log.
    let files = disk.files().into_iter();
    let files = files.filter(|(name, _)| !name.starts_with(".kepler/local/"));
    let files = files.map(|(name, bytes)| {
        let name = name.replace("/tasks/", "/Tasks/");
        (name.replace("/decisions/", "/Decisions/"), bytes)
    });
    let disk = Memory::new(files.collect::<Files>(), None, How::Nothing);
    let hub = &mut try_open(disk.clone(), &clock).unwrap();
    let brief = Agent::join(hub, "bob").brief(hub);
    assert_eq!((brief.tasks.len(), brief.decisions.len()), (1, 1));
}
