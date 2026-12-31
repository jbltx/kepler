//! The one thread that has the hub. The connections send it their calls.
//!
//! It never waits for a client. A [`Request::Wait`] without news is put aside until there is some,
//! so the calls of others go on. A [`Request::Playtest`], and what a submit plays, runs somewhere else, see
//! [`Players`](crate::players).

use std::{
    sync::mpsc::{Receiver, RecvError, RecvTimeoutError, Sender},
    time::{Duration, Instant},
};

use kepler_protocol::{
    AgentId, Sequence, SessionId,
    hub::{Call, FromHub, Refusal, Reply, Request},
};

use crate::{
    Hub,
    players::{Ended, Players},
    tokens::refused,
};

/// What a connection tells the owner.
pub(crate) enum Order {
    Call(Job, Done),
    /// A call of an agent with a token of its own.
    CallAs(AgentId, Job, Done),
    /// The client that opened this session went away without a goodbye.
    Lost(SessionId),
    /// A playtest ended.
    Played(Box<Ended>),
}

/// Dropped once the owner is done with a call, also if the answer comes later. Until then, nobody
/// else has a turn, see [`Turns`](crate::turns::Turns).
pub(crate) type Done = Sender<()>;

pub(crate) struct Job {
    pub call: Call,
    pub reply: Sender<FromHub>,
}

struct Waiting {
    job: Job,
    after: Sequence,
    until: Instant,
}

pub(crate) struct Owner {
    hub: Hub,
    waiting: Vec<Waiting>,
    /// The end of the log when it last looked for news.
    seen: Sequence,
    /// Nobody waits longer than this. Then the client asks again, which also renews its lease.
    longest: Duration,
    /// `None` if this hub has no game.
    players: Option<Players>,
}

impl Owner {
    pub fn new(hub: Hub, longest: Duration, players: Option<Players>) -> Self {
        // A session must not end while it waits.
        let half = Duration::from_secs(hub.config.lease.into()) / 2;
        Self {
            seen: hub.state.end(),
            hub,
            waiting: vec![],
            longest: longest.min(half),
            players,
        }
    }

    pub fn run(mut self, orders: &Receiver<Order>) {
        loop {
            let order = match self.next() {
                None => orders
                    .recv()
                    .map_err(|RecvError| RecvTimeoutError::Disconnected),
                Some(until) => orders.recv_timeout(until.saturating_duration_since(Instant::now())),
            };
            match order {
                Ok(Order::Call(job, done)) => {
                    self.take(job);
                    drop(done);
                }
                Ok(Order::CallAs(agent, job, done)) => {
                    match self.hub.check_name(&agent, &job.call) {
                        Ok(()) => self.take(job),
                        Err(refusal) => {
                            let _ = job.reply.send(refused(&job.call, refusal));
                        }
                    }
                    drop(done);
                }
                Ok(Order::Lost(session)) => {
                    // If the disk fails, its lease still ends it.
                    let _ = self.hub.abandon(&session);
                }
                Ok(Order::Played(ended)) => {
                    if let Some(players) = &mut self.players {
                        players.ended(&mut self.hub, *ended);
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            self.wake(Instant::now());
        }
    }

    /// When somebody has waited long enough.
    fn next(&self) -> Option<Instant> {
        let waiting = self.waiting.iter().map(|waiting| waiting.until);
        let queued = self.players.as_ref().and_then(Players::until);
        waiting.chain(queued).min()
    }

    fn take(&mut self, job: Job) {
        if let (Some(players), Request::Playtest { .. }) = (&mut self.players, &job.call.request) {
            return players.take(&mut self.hub, job);
        }
        if let (Some(players), Request::Submit { .. }) = (&mut self.players, &job.call.request) {
            return players.submit(&mut self.hub, job);
        }
        if let (Some(players), Request::Scenes { .. }) = (&self.players, &job.call.request) {
            return players.scenes(&mut self.hub, job);
        }
        if let (Some(players), Request::Edit { edit, workspace }) =
            (&self.players, &job.call.request)
            && workspace.is_none()
            && let Err(Refusal { code, message }) = players.check_direct(&self.hub, edit)
        {
            let reply = self.hub.refuse_call(&job.call, code, &message);
            let _ = job.reply.send(reply);
            return;
        }
        let Request::Wait { seconds, .. } = job.call.request else {
            let reply = self.hub.call(job.call);
            // An error means that the client is gone.
            let _ = job.reply.send(reply);
            return;
        };
        let reply = self.hub.call(job.call.clone());
        let after = match &reply {
            FromHub::Reply {
                result: Ok(Reply::Entries { entries, next }),
                inbox,
                ..
            } if entries.is_empty() && inbox.is_empty() => Some(*next),
            _ => None,
        };
        match after {
            Some(after) if seconds > 0 => {
                let time = Duration::from_secs(seconds.into()).min(self.longest);
                let until = Instant::now() + time;
                self.waiting.push(Waiting { job, after, until });
            }
            _ => {
                let _ = job.reply.send(reply);
            }
        }
    }

    /// Answers whoever has news or waited long enough.
    fn wake(&mut self, now: Instant) {
        if let Some(players) = &mut self.players {
            players.go_on(&mut self.hub, now);
        }
        loop {
            let changed = self.hub.state.end() != self.seen;
            self.seen = self.hub.state.end();
            let hub = &self.hub;
            let is_due = |waiting: &mut Waiting| {
                let session = waiting.job.call.session.as_ref();
                waiting.until <= now || (changed && hub.has_news(session, waiting.after))
            };
            let due: Vec<_> = self.waiting.extract_if(.., is_due).collect();
            if due.is_empty() {
                return;
            }
            for Waiting { job, .. } in due {
                // This can end sessions, and that is news for others. So look again.
                let _ = job.reply.send(self.hub.call(job.call));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{
        io,
        sync::{
            Arc, Mutex,
            atomic::{AtomicUsize, Ordering::SeqCst},
            mpsc::{TryRecvError, channel},
        },
        thread,
    };

    use kepler_protocol::{
        Pattern, Text, VERSION, WorkspaceId,
        hub::{Code, Entry, Event, Recipient, Role},
    };
    use serde_json::json;

    use super::*;
    use crate::{Config, Disk, Folder, Kind, Member, Playtests, Program, machine::Machine};

    struct Project(std::path::PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MINUTE: Duration = Duration::from_secs(60);

    fn owner(lease: u32) -> (Owner, Project) {
        owner_on(lease, |folder| Box::new(folder))
    }

    fn owner_on(lease: u32, disk: impl FnOnce(Folder) -> Box<dyn Disk>) -> (Owner, Project) {
        let name = format!("kepler-owner-{}", crate::private::secret().unwrap());
        let project = Project(std::env::temp_dir().join(name));
        std::fs::create_dir(&project.0).unwrap();
        let members = ["ada", "bob"].map(|name| Member {
            agent: AgentId(name.into()),
            roles: vec![Role::Author],
            writes: vec![Pattern::parse("**").unwrap()],
        });
        let config = Config {
            members: members.into(),
            lease,
        };
        let disk = disk(Folder::open(&project.0).unwrap());
        let hub = Hub::open(disk, Box::new(Machine), config).unwrap();
        (Owner::new(hub, MINUTE, None), project)
    }

    fn send(owner: &mut Owner, session: Option<&SessionId>, request: Request) -> Receiver<FromHub> {
        let (reply, answer) = channel();
        let call = Call {
            id: 1,
            session: session.cloned(),
            request,
        };
        owner.take(Job { call, reply });
        owner.wake(Instant::now());
        answer
    }

    fn join(owner: &mut Owner, name: &str) -> (SessionId, Sequence) {
        let open = Request::Open {
            version: VERSION,
            agent: AgentId(name.into()),
            role: Role::Author,
            goal: Text::new("a goal").unwrap(),
        };
        match send(owner, None, open).try_recv() {
            Ok(FromHub::Reply {
                result: Ok(Reply::Opened { session }),
                ..
            }) => (session.id, session.cursor),
            other => panic!("{other:?}"),
        }
    }

    fn say(to: &str) -> Request {
        Request::Say {
            to: Recipient::Agent(AgentId(to.into())),
            thread: None,
            text: Text::new("hello").unwrap(),
            links: vec![],
        }
    }

    fn entries(answer: &Receiver<FromHub>) -> Vec<Entry> {
        match answer.try_recv() {
            Ok(FromHub::Reply {
                result: Ok(Reply::Entries { entries, .. }),
                ..
            }) => entries,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_wait_ends_with_news_for_that_session_and_holds_nobody_up() {
        let (mut owner, _project) = owner(600);
        let (ada, _) = join(&mut owner, "ada");
        let (bob, after) = join(&mut owner, "bob");
        let wait = Request::Wait { after, seconds: 50 };
        let waiting = send(&mut owner, Some(&ada), wait);
        assert_eq!(waiting.try_recv(), Err(TryRecvError::Empty));

        // Others go on, and what isn't for her doesn't wake her.
        send(&mut owner, Some(&bob), say("bob")).try_recv().unwrap();
        assert_eq!(waiting.try_recv(), Err(TryRecvError::Empty));

        send(&mut owner, Some(&bob), say("ada")).try_recv().unwrap();
        let news = entries(&waiting);
        assert!(matches!(
            &news[..],
            [Entry {
                event: Event::Said { .. },
                ..
            }]
        ));
        assert!(owner.waiting.is_empty());
    }

    #[test]
    fn a_wait_ends_when_its_time_is_up() {
        let (mut owner, _project) = owner(600);
        let (ada, after) = join(&mut owner, "ada");
        let wait = |seconds| Request::Wait { after, seconds };
        let short = send(&mut owner, Some(&ada), wait(5));
        let long = send(&mut owner, Some(&ada), wait(u32::MAX));
        owner.wake(Instant::now() + Duration::from_secs(6));
        assert_eq!(entries(&short), []);
        assert_eq!(long.try_recv(), Err(TryRecvError::Empty));
        owner.wake(Instant::now() + MINUTE + Duration::from_secs(1));
        assert_eq!(entries(&long), []);
        assert_eq!(entries(&send(&mut owner, Some(&ada), wait(0))), []);
    }

    /// Otherwise the lease of a quiet session runs out while its agent waits.
    #[test]
    fn a_wait_is_shorter_than_the_lease() {
        let (mut owner, _project) = owner(20);
        let (ada, after) = join(&mut owner, "ada");
        let wait = Request::Wait { after, seconds: 50 };
        let waiting = send(&mut owner, Some(&ada), wait);
        owner.wake(Instant::now() + Duration::from_secs(11));
        assert_eq!(entries(&waiting), []);
    }

    #[test]
    fn a_wait_ends_with_its_session() {
        let (mut owner, _project) = owner(600);
        let (ada, after) = join(&mut owner, "ada");
        let wait = Request::Wait { after, seconds: 50 };
        let waiting = send(&mut owner, Some(&ada), wait);
        send(&mut owner, Some(&ada), Request::Close {});
        match waiting.try_recv() {
            Ok(FromHub::Reply {
                result: Err(refusal),
                ..
            }) => assert_eq!(refusal.code, Code::NoSession),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_playtest_does_not_wait_forever_for_its_turn() {
        let (mut owner, _project) = owner(600);
        // Both lanes stay here, so nobody gets a turn anymore.
        let _ended = play_with(&mut owner, Arc::new(park));
        let (ada, after) = join(&mut owner, "ada");
        assert_eq!(owner.next(), None);
        let playtest = || Request::Playtest {
            scene: "Field".into(),
            script: serde_json::from_str(r#"{ "steps": [] }"#).unwrap(),
            workspace: None,
        };
        let playing = [(); 2].map(|()| send(&mut owner, Some(&ada), playtest()));
        assert_eq!(owner.next(), None);
        let queued = send(&mut owner, Some(&ada), playtest());

        // The owner wakes up for it, or earlier for others.
        let until = owner.next().unwrap();
        assert!(until <= Instant::now() + MINUTE);
        let wait = Request::Wait { after, seconds: 5 };
        let _waiting = send(&mut owner, Some(&ada), wait);
        assert!(owner.next().unwrap() < until);
        owner.wake(until.checked_sub(Duration::from_millis(1)).unwrap());
        assert_eq!(queued.try_recv(), Err(TryRecvError::Empty));
        owner.wake(until);
        match queued.try_recv() {
            Ok(FromHub::Reply {
                result: Err(refusal),
                ..
            }) => assert!(refusal.message.contains("didn't run"), "{refusal:?}"),
            other => panic!("{other:?}"),
        }
        assert_eq!(owner.next(), None);
        for one in playing {
            assert_eq!(one.try_recv(), Err(TryRecvError::Empty));
        }
    }

    fn park() -> io::Result<std::process::Command> {
        loop {
            thread::park();
        }
    }

    fn play_with(owner: &mut Owner, program: Program) -> Receiver<Order> {
        let playtests = Playtests {
            documents: Pattern::parse("game/**").unwrap(),
            scripts: Pattern::parse("playtests/**").unwrap(),
            scene: "Field".into(),
            program,
            scenes: Arc::new(|_, _| vec![]),
            longest: MINUTE,
        };
        let (orders, ended) = channel();
        owner.players = Some(Players::new(playtests, &orders).unwrap());
        ended
    }

    fn request(request: serde_json::Value) -> Request {
        serde_json::from_value(request).unwrap()
    }

    fn edit(at: &str, workspace: Option<&WorkspaceId>) -> Request {
        let changes = json!([{ "do": "set", "path": at, "value": { "damage": 2 } }]);
        let edit = json!({ "base": 0, "reads": [], "changes": changes, "why": "a try" });
        request(json!({ "type": "edit", "edit": edit, "workspace": workspace }))
    }

    fn playtest(seconds: u32) -> Request {
        let script = json!({ "steps": [{ "advance": seconds }] });
        request(json!({ "type": "playtest", "scene": "Field", "script": script }))
    }

    fn result(answer: &Receiver<FromHub>) -> Result<Reply, Refusal> {
        match answer.try_recv() {
            Ok(FromHub::Reply { result, .. }) => result,
            other => panic!("{other:?}"),
        }
    }

    /// Submits a workspace that changes the game.
    fn submit(owner: &mut Owner, session: &SessionId) -> Receiver<FromHub> {
        let fork = send(owner, Some(session), Request::Fork {});
        let Ok(Reply::Forked { workspace, .. }) = result(&fork) else {
            panic!("it isn't forked")
        };
        let edited = send(
            owner,
            Some(session),
            edit("game/rules.json", Some(&workspace)),
        );
        assert!(matches!(result(&edited), Ok(Reply::Edited { .. })));
        let submit = json!({ "type": "submit", "workspace": workspace, "why": "harder" });
        send(owner, Some(session), request(submit))
    }

    /// A disk that can't give a list of the playtests, or gives a very long one.
    struct Broken(Folder, bool);

    impl Disk for Broken {
        fn entries(&self, folder: &str) -> io::Result<Vec<(String, Kind)>> {
            match (folder, self.1) {
                ("playtests", true) => Ok((0..=10_000)
                    .map(|i| (format!("{i}.json"), Kind::File))
                    .collect()),
                ("playtests", false) => Err(io::Error::other("it is locked")),
                _ => self.0.entries(folder),
            }
        }
        fn read(&self, file: &str, limit: usize) -> io::Result<Option<Vec<u8>>> {
            self.0.read(file, limit)
        }
        fn read_at(&self, file: &str, from: u64, into: &mut [u8]) -> io::Result<usize> {
            self.0.read_at(file, from, into)
        }
        fn make_folder(&mut self, folder: &str) -> io::Result<()> {
            self.0.make_folder(folder)
        }
        fn append(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
            self.0.append(file, bytes)
        }
        fn cut(&mut self, file: &str, length: u64) -> io::Result<()> {
            self.0.cut(file, length)
        }
        fn put(&mut self, file: &str, bytes: &[u8]) -> io::Result<()> {
            self.0.put(file, bytes)
        }
        fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
            self.0.rename(from, to)
        }
        fn remove(&mut self, file: &str) -> io::Result<()> {
            self.0.remove(file)
        }
        fn sync_file(&mut self, file: &str) -> io::Result<()> {
            self.0.sync_file(file)
        }
        fn sync_folder(&mut self, folder: &str) -> io::Result<()> {
            self.0.sync_folder(folder)
        }
    }

    #[test]
    fn playtests_that_can_not_be_listed_are_not_skipped() {
        for (many, why) in [(true, "more than 10000"), (false, "it is locked")] {
            let (mut owner, project) = owner_on(600, |folder| {
                Box::new(Broken(folder, many)) as Box<dyn Disk>
            });
            std::fs::create_dir(project.0.join("playtests")).unwrap();
            let _ended = play_with(&mut owner, Arc::new(park));
            let (ada, _) = join(&mut owner, "ada");
            let direct = send(&mut owner, Some(&ada), edit("game/rules.json", None));
            let submitted = submit(&mut owner, &ada);
            for (answer, end) in [(direct, "changed"), (submitted, "merged")] {
                let message = result(&answer).unwrap_err().message;
                assert!(
                    message.starts_with("the hub can't get the playtests in playtests/**"),
                    "{message}"
                );
                assert!(message.contains(why), "{message}");
                assert!(
                    message.ends_with(&format!("Nothing was {end}")),
                    "{message}"
                );
            }
            assert!(!project.0.join("game").exists());
            // What is no part of the game needs no playtest.
            let docs = send(&mut owner, Some(&ada), edit("docs/a.json", None));
            assert!(matches!(result(&docs), Ok(Reply::Edited { .. })));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_playtest_that_can_not_run_is_not_skipped() {
        use std::os::unix::fs::symlink;
        let script = r#"{ "steps": [{ "advance": 1 }] }"#;
        let elsewhere = |project: &Project| {
            let folder = project.0.join("elsewhere");
            std::fs::create_dir(&folder).unwrap();
            std::fs::write(folder.join("a.json"), script).unwrap();
            folder
        };
        type Make = fn(&Project, &std::path::Path);
        // A valid name, but too long for a pattern `{folder}/**`, and so for any playtest in it.
        let long = format!("playtests/{}", "a".repeat(117));
        let cases: [(&str, Make); 4] = [
            ("playtests/walk into lava.json", |project, _| {
                write_playtests(project, &[("walk into lava.json", "{}")]);
            }),
            (&format!("{long}/a.json"), |project, _| {
                let long = project.0.join("playtests").join("a".repeat(117));
                std::fs::create_dir_all(&long).unwrap();
                std::fs::write(long.join("a.json"), "{}").unwrap();
            }),
            ("playtests/a.json", |project, folder| {
                write_playtests(project, &[]);
                symlink(folder.join("a.json"), project.0.join("playtests/a.json")).unwrap();
            }),
            ("playtests", |project, folder| {
                symlink(folder, project.0.join("playtests")).unwrap();
            }),
        ];
        for (name, make) in cases {
            let (mut owner, project) = owner(600);
            make(&project, &elsewhere(&project));
            let _ended = play_with(&mut owner, Arc::new(park));
            let (ada, _) = join(&mut owner, "ada");
            let direct = send(&mut owner, Some(&ada), edit("game/rules.json", None));
            let submitted = submit(&mut owner, &ada);
            for (answer, end) in [(direct, "changed"), (submitted, "merged")] {
                let message = result(&answer).unwrap_err().message;
                assert!(
                    message.starts_with("the hub can't get the playtests in playtests/**"),
                    "{message}"
                );
                assert!(message.contains(&format!("`{name}` ")), "{message}");
                assert!(message.contains("can't run"), "{message}");
                assert!(
                    message.ends_with(&format!("Nothing was {end}")),
                    "{message}"
                );
            }
            assert!(!project.0.join("game").exists());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_playtest_whose_name_is_not_unicode_is_not_skipped() {
        use std::os::unix::ffi::OsStrExt;
        let (mut owner, project) = owner(600);
        write_playtests(&project, &[]);
        let name = std::ffi::OsStr::from_bytes(b"\xff.json");
        match std::fs::write(project.0.join("playtests").join(name), "{}") {
            // macOS refuses such a name, so there is nothing to skip.
            Err(_) if cfg!(target_os = "macos") => return,
            written => written.unwrap(),
        }
        let _ended = play_with(&mut owner, Arc::new(park));
        let (ada, _) = join(&mut owner, "ada");
        let direct = send(&mut owner, Some(&ada), edit("game/rules.json", None));
        let submitted = submit(&mut owner, &ada);
        for answer in [direct, submitted] {
            let message = result(&answer).unwrap_err().message;
            assert!(
                message.contains("`playtests/\u{fffd}.json` can't run"),
                "{message}"
            );
        }
        assert!(!project.0.join("game").exists());
    }

    #[test]
    fn a_file_that_is_no_playtest_may_have_any_name() {
        let (mut owner, project) = owner(600);
        write_playtests(&project, &[("read me.txt", "")]);
        let _ended = play_with(&mut owner, Arc::new(park));
        let (ada, _) = join(&mut owner, "ada");
        let submitted = submit(&mut owner, &ada);
        assert!(matches!(result(&submitted), Ok(Reply::Edited { .. })));
        let direct = send(&mut owner, Some(&ada), edit("game/other.json", None));
        assert!(matches!(result(&direct), Ok(Reply::Edited { .. })));
    }

    fn write_playtests(project: &Project, scripts: &[(&str, &str)]) {
        std::fs::create_dir(project.0.join("playtests")).unwrap();
        for (name, script) in scripts {
            std::fs::write(project.0.join("playtests").join(name), script).unwrap();
        }
    }

    #[test]
    fn a_submit_that_ends_at_once_plays_nothing() {
        let (mut owner, project) = owner(600);
        write_playtests(
            &project,
            &[("a.json", r#"{ "steps": [] }"#), ("b.json", "{}")],
        );
        let _ended = play_with(&mut owner, Arc::new(park));
        let (ada, _) = join(&mut owner, "ada");
        let (bob, _) = join(&mut owner, "bob");
        let submitted = submit(&mut owner, &ada);
        assert!(matches!(result(&submitted), Ok(Reply::Unplayable { .. })));
        // Both lanes are free, so nobody waits.
        let _playing = [1, 2].map(|i| send(&mut owner, Some(&bob), playtest(i)));
        assert_eq!(owner.next(), None);
    }

    #[test]
    fn what_waits_for_a_submit_goes_when_the_submit_ends() {
        let (mut owner, project) = owner(600);
        write_playtests(
            &project,
            &[
                ("a.json", r#"{ "steps": [{ "advance": 1 }] }"#),
                ("b.json", r#"{ "steps": [{ "advance": 2 }] }"#),
            ],
        );
        // Each start of the program waits for its own gate, and then fails.
        let (gates, waits): (Vec<_>, Vec<_>) = (0..4)
            .map(|_| channel::<()>())
            .map(|(gate, wait)| (gate, Mutex::new(wait)))
            .unzip();
        let (count, (started, starts)) = (AtomicUsize::new(0), channel());
        let program = move || {
            let i = count.fetch_add(1, SeqCst);
            started.send(i).unwrap();
            let _ = waits[i].lock().unwrap().recv();
            Err(io::Error::other("no such program"))
        };
        let ended = play_with(&mut owner, Arc::new(program));
        let (ada, _) = join(&mut owner, "ada");
        let (bob, _) = join(&mut owner, "bob");

        let playing = send(&mut owner, Some(&bob), playtest(3));
        assert_eq!(starts.recv_timeout(MINUTE), Ok(0));
        let submitted = submit(&mut owner, &ada);
        assert_eq!(starts.recv_timeout(MINUTE), Ok(1));
        assert!(owner.next().is_some(), "her second playtest waits");

        gates[1].send(()).unwrap();
        let Ok(Order::Played(first)) = ended.recv_timeout(MINUTE) else {
            panic!("it didn't end")
        };
        owner
            .players
            .as_mut()
            .unwrap()
            .ended(&mut owner.hub, *first);
        let refusal = result(&submitted).unwrap_err();
        assert!(
            refusal.message.starts_with("playtests/a.json: "),
            "{refusal:?}"
        );
        assert_eq!(owner.next(), None);

        // The lane is free for him.
        let _next = send(&mut owner, Some(&bob), playtest(4));
        assert_eq!(owner.next(), None);
        assert_eq!(playing.try_recv(), Err(TryRecvError::Empty));
    }
}
