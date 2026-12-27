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
    Sequence, SessionId,
    hub::{Call, Code, FromHub, Reply, Request},
};

use crate::{
    Hub,
    players::{Ended, Players},
};

/// What a connection tells the owner.
pub(crate) enum Order {
    Call(Job),
    /// The client that opened this session went away without a goodbye.
    Lost(SessionId),
    /// A playtest ended.
    Played(Box<Ended>),
}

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
                Ok(Order::Call(job)) => self.take(job),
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
        if let (Some(players), Request::Edit { edit, workspace }) =
            (&self.players, &job.call.request)
            && workspace.is_none()
            && players.refuses(&self.hub, edit)
        {
            let reply = self.hub.refuse_call(
                &job.call,
                Code::NotAllowed,
                "this project has playtests, and an edit of the game must pass them. Fork a \
                 workspace, edit there and submit it. Nothing was changed",
            );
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
        sync::{
            Arc,
            mpsc::{TryRecvError, channel},
        },
        thread,
    };

    use kepler_protocol::{
        AgentId, Pattern, Text, VERSION,
        hub::{Code, Entry, Event, Recipient, Role},
    };

    use super::*;
    use crate::{Config, Folder, Member, Playtests, machine::Machine};

    struct Project(std::path::PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    const MINUTE: Duration = Duration::from_secs(60);

    fn owner(lease: u32) -> (Owner, Project) {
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
        let disk = Box::new(Folder::open(&project.0).unwrap());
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
        let playtests = Playtests {
            documents: Pattern::parse("game/**").unwrap(),
            scripts: Pattern::parse("playtests/**").unwrap(),
            scene: "Arena".into(),
            // Both lanes stay here, so nobody gets a turn anymore.
            program: Arc::new(|| {
                loop {
                    thread::park();
                }
            }),
            longest: MINUTE,
        };
        let (orders, _ended) = channel();
        owner.players = Some(Players::new(playtests, &orders).unwrap());
        let (ada, after) = join(&mut owner, "ada");
        assert_eq!(owner.next(), None);
        let playtest = || Request::Playtest {
            scene: "Arena".into(),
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
}
