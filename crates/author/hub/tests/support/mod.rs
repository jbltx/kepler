//! A project in a temporary folder, and agents that work on it.
#![allow(dead_code)] // each test file uses a part of it

use std::{
    fs, io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU32, AtomicU64, Ordering::SeqCst},
    },
};

use kepler_hub::{Config, Disk, Folder, Host, Hub, Member};
use kepler_protocol::{
    AgentId, Data, Path, Pattern, Revision, Sequence, SessionId, Text, VERSION,
    edit::{Change, ChangedBy, Conflict, Edit, Outcome},
    hub::{Brief, Call, Code, Entry, Event, FromHub, Link, Refusal, Reply, Request, Role, Session},
};
use serde_json::Value;

pub const LEASE: u32 = 600;
pub const LOG: &str = ".kepler/local/log.jsonl";

pub fn path(text: &str) -> Path {
    Path::parse(text).unwrap()
}

pub fn pattern(text: &str) -> Pattern {
    Pattern::parse(text).unwrap()
}

pub fn text(text: &str) -> Text {
    Text::new(text).unwrap()
}

pub fn agent(name: &str) -> AgentId {
    AgentId(name.into())
}

/// Which agent made the change that a conflict is about, and why.
pub fn changed_by(conflict: &Conflict) -> (AgentId, String) {
    match &conflict.by {
        ChangedBy::Agent { agent, why } => (agent.clone(), why.untrusted_text.clone()),
        ChangedBy::Outside => panic!("this change came from outside: {conflict:?}"),
    }
}

pub fn set(at: &str, value: Value) -> Change {
    Change::Set {
        path: path(at),
        value: Data::new(value).unwrap(),
    }
}

pub fn remove(at: &str) -> Change {
    Change::Remove { path: path(at) }
}

pub fn insert(at: &str, value: Value) -> Change {
    Change::Insert {
        path: path(at).try_into().unwrap(),
        value: Data::new(value).unwrap(),
    }
}

pub fn edit(base: Revision, reads: &[&str], changes: Vec<Change>, why: &str) -> Request {
    Request::Edit {
        edit: Edit {
            base,
            reads: reads.iter().map(|read| path(read)).collect(),
            changes: changes.try_into().unwrap(),
            why: text(why),
            links: vec![],
        },
        workspace: None,
    }
}

/// Ids and time that a test controls. Ids go on over a restart, like real ones.
#[derive(Clone, Default)]
pub struct Clock {
    pub now: Arc<AtomicU64>,
    ids: Arc<AtomicU64>,
}

impl Clock {
    pub fn pass(&self, seconds: u64) {
        self.now.fetch_add(seconds * 1000, SeqCst);
    }
}

impl Host for Clock {
    fn now(&mut self) -> u64 {
        self.now.load(SeqCst)
    }

    fn id(&mut self) -> String {
        format!("id-{}", self.ids.fetch_add(1, SeqCst))
    }
}

pub struct Project {
    pub root: PathBuf,
    pub clock: Clock,
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Project {
    pub fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("hub-{}-{}", std::process::id(), NEXT.fetch_add(1, SeqCst));
        let root = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let project = Self {
            root,
            clock: Clock::default(),
        };
        for (file, text) in files {
            project.write(file, text);
        }
        project
    }

    pub fn write(&self, file: &str, text: &str) {
        let file = self.root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    pub fn text(&self, file: &str) -> Option<String> {
        fs::read_to_string(self.root.join(file)).ok()
    }

    pub fn json(&self, file: &str) -> Option<Value> {
        Some(serde_json::from_str(&self.text(file)?).unwrap())
    }

    pub fn files(&self, folder: &str) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.root.join(folder)) else {
            return vec![];
        };
        let name = |e: io::Result<fs::DirEntry>| e.unwrap().file_name().into_string().unwrap();
        entries
            .map(|entry| format!("{folder}/{}", name(entry)))
            .collect()
    }

    pub fn folder(&self) -> Folder {
        Folder::open(&self.root).unwrap()
    }

    pub fn try_open(&self, disk: impl Disk + 'static) -> Result<Hub, Refusal> {
        try_open(disk, &self.clock)
    }

    pub fn open(&self) -> Hub {
        self.try_open(self.folder()).unwrap()
    }
}

pub fn try_open(disk: impl Disk + 'static, clock: &Clock) -> Result<Hub, Refusal> {
    let member = |name: &str, roles: &[Role], writes: &[&str]| Member {
        agent: agent(name),
        roles: roles.to_vec(),
        writes: writes.iter().map(|w| pattern(w)).collect(),
    };
    let config = Config {
        members: vec![
            member("ada", &[Role::Author], &["**"]),
            member("bob", &[Role::Author], &["**"]),
            member("eve", &[Role::Author], &["effects/**"]),
            member("rev", &[Role::Reviewer], &["**"]),
            member("cora", &[Role::Coordinator], &["**"]),
            member("pat", &[Role::Player], &["**"]),
        ],
        lease: LEASE,
    };
    Hub::open(Box::new(disk), Box::new(clock.clone()), config)
}

/// Calls the hub, and also returns the inbox.
pub fn call(
    hub: &mut Hub,
    session: Option<&SessionId>,
    request: Request,
) -> (Result<Reply, Refusal>, Vec<Entry>) {
    let call = Call {
        id: 7,
        session: session.cloned(),
        request,
    };
    // As it goes over the network.
    let call = serde_json::from_str(&serde_json::to_string(&call).unwrap()).unwrap();
    let reply = serde_json::to_string(&hub.call(call)).unwrap();
    match serde_json::from_str(&reply).unwrap() {
        FromHub::Reply {
            id: 7,
            result,
            inbox,
        } => (result, inbox),
        other => panic!("{other:?}"),
    }
}

pub fn open(name: &str, role: Role) -> Request {
    Request::Open {
        version: VERSION,
        agent: agent(name),
        role,
        goal: text(&format!("the goal of {name}")),
    }
}

/// An agent with an open session.
pub struct Agent {
    pub session: Session,
    pub inbox: Vec<Entry>,
}

impl Agent {
    pub fn join(hub: &mut Hub, name: &str) -> Self {
        let role = match name {
            "rev" => Role::Reviewer,
            "cora" => Role::Coordinator,
            "pat" => Role::Player,
            _ => Role::Author,
        };
        match call(hub, None, open(name, role)) {
            (Ok(Reply::Opened { session }), inbox) => Self { session, inbox },
            other => panic!("{other:?}"),
        }
    }

    pub fn call(&mut self, hub: &mut Hub, request: Request) -> Result<Reply, Refusal> {
        let (result, inbox) = call(hub, Some(&self.session.id), request);
        self.inbox = inbox;
        result
    }

    pub fn code(&mut self, hub: &mut Hub, request: Request) -> Code {
        self.call(hub, request).unwrap_err().code
    }

    pub fn read(&mut self, hub: &mut Hub, at: &str) -> (Revision, Option<Value>) {
        let request = Request::Read {
            paths: vec![path(at)].try_into().unwrap(),
            workspace: None,
        };
        match self.call(hub, request) {
            Ok(Reply::Values {
                revision,
                mut values,
            }) => (revision, values.remove(0).value),
            other => panic!("{other:?}"),
        }
    }

    /// The value at a path, as it was at some revision.
    pub fn at(&mut self, hub: &mut Hub, at: &str, revision: u64) -> Result<Option<Value>, Refusal> {
        let follow = Request::Follow {
            link: Link::Value {
                path: path(at),
                revision: Revision(revision),
            },
            after: Sequence(0),
        };
        match self.call(hub, follow)? {
            Reply::Values { values, .. } => Ok(values.into_iter().next().unwrap().value),
            other => panic!("{other:?}"),
        }
    }

    pub fn edit(&mut self, hub: &mut Hub, request: Request) -> Outcome {
        match self.call(hub, request) {
            Ok(Reply::Edited { outcome }) => outcome,
            other => panic!("{other:?}"),
        }
    }

    pub fn applied(&mut self, hub: &mut Hub, request: Request) -> Revision {
        match self.edit(hub, request) {
            Outcome::Applied { revision } => revision,
            other => panic!("{other:?}"),
        }
    }

    pub fn conflicts(&mut self, hub: &mut Hub, request: Request) -> (Revision, Vec<Conflict>) {
        match self.edit(hub, request) {
            Outcome::Conflict {
                revision,
                conflicts,
            } => (revision, conflicts),
            other => panic!("{other:?}"),
        }
    }

    pub fn brief(&mut self, hub: &mut Hub) -> Brief {
        match self.call(hub, Request::Brief {}) {
            Ok(Reply::Brief { brief }) => brief,
            other => panic!("{other:?}"),
        }
    }

    /// What the last inbox was about.
    pub fn heard(&self) -> Vec<&Event> {
        self.inbox.iter().map(|entry| &entry.event).collect()
    }
}
