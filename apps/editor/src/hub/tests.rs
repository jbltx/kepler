//! The hub's side of the editor, against a real hub on this machine.

use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicU32, Ordering::SeqCst},
    thread,
    time::{Duration, Instant},
};

use super::{
    Ask, Connection, Desk, Heard, Link,
    inspector::{self, typed},
    news::{Line, Target},
};
use kepler_hub::{Access, Client, Found, Limits, Server};
use kepler_protocol::{
    AgentId, ContentHash, Data, DecisionId, Document, GameId, Path, Pattern, ReplayId, Revision,
    Seed, Sequence, SessionId, StateHash, TaskId, Text, ThreadId, VERSION, WorkspaceId,
    edit::{Change, ChangedBy, Edit, Outcome, Problem},
    hub::{
        Asked, Author, Clash, Code, Entry, Event, Game, Link as Evidence, NoResult, Recipient,
        Reply, Request, Role, Stopped, TaskState, Tool, Untrusted,
    },
    playtest::Failure,
};
use serde_json::{Value, json};

const SPARK: &str = "abilities/spark.json";
const FROST: &str = "abilities/frost.json";

struct Project {
    root: PathBuf,
}

impl Project {
    /// A project with a hub that runs until the tests end. `mia` is a person in the editor.
    fn new() -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!(
            "editor-hub-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, SeqCst)
        );
        let root = std::env::temp_dir().join(name);
        let _ = fs::remove_dir_all(&root);
        let member = |agent| json!({ "agent": agent, "roles": ["author"], "writes": ["**"] });
        let config = json!({ "members": [member("ada"), member("mia")] });
        let project = Self { root };
        project.write(".kepler/hub.json", &config.to_string());
        project.write(SPARK, r#"{ "damage": 10, "name": "Spark", "fast": false }"#);
        project.write(FROST, r#"{ "damage": 5 }"#);
        let Ok(Found::Here(server)) = Server::start(&project.root, Limits::default(), None) else {
            panic!("another hub runs")
        };
        thread::spawn(move || server.run());
        project
    }

    fn write(&self, file: &str, text: &str) {
        let file = self.root.join(file);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    }

    fn editor(&self) -> Link {
        Link::open(&Access::Here(self.root.clone()), "mia", Role::Author).unwrap()
    }

    fn agent(&self) -> Agent {
        let mut client = Client::connect(&self.root).unwrap();
        let open = Request::Open {
            version: VERSION,
            agent: AgentId("ada".into()),
            role: Role::Author,
            goal: text("tune the spark"),
        };
        let Ok((Ok(Reply::Opened { session }), _)) = client.call(None, open) else {
            panic!("ada can't open a session")
        };
        Agent {
            client,
            session: session.id,
        }
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Another session, as an agent has it.
struct Agent {
    client: Client,
    session: SessionId,
}

impl Agent {
    fn call(&mut self, request: Request) -> Reply {
        let (result, _) = self.client.call(Some(&self.session), request).unwrap();
        result.unwrap()
    }

    fn set(&mut self, at: &str, value: Value, why: &str) -> Revision {
        let Reply::Values { revision, .. } = self.call(Request::Read {
            paths: vec![path(at)].try_into().unwrap(),
            workspace: None,
        }) else {
            panic!()
        };
        let edit = Edit {
            base: revision,
            reads: vec![],
            changes: vec![set(at, value)].try_into().unwrap(),
            why: text(why),
            links: vec![],
        };
        match self.call(Request::Edit {
            edit,
            workspace: None,
        }) {
            Reply::Edited {
                outcome: Outcome::Applied { revision },
            } => revision,
            other => panic!("{other:?}"),
        }
    }
}

fn text(text: &str) -> Text {
    Text::new(text).unwrap()
}

fn path(text: &str) -> Path {
    Path::parse(text).unwrap()
}

fn document(text: &str) -> Document {
    path(text).try_into().unwrap()
}

fn set(at: &str, value: Value) -> Change {
    Change::Set {
        path: path(at),
        value: Data::new(value).unwrap(),
    }
}

/// Sends what the desk asks for, and gives it the answers, until it asks no more.
fn pump(desk: &mut Desk, link: &mut Link) {
    for _ in 0..10 {
        let asks = desk.take_asks();
        if asks.is_empty() {
            return;
        }
        for ask in asks {
            desk.hear(link.answer(ask));
        }
    }
    panic!("the desk keeps asking");
}

fn news(desk: &mut Desk, link: &mut Link) {
    desk.hear(link.answer(Ask::News));
    pump(desk, link);
}

fn value(desk: &Desk, pointer: &str) -> Option<Value> {
    let open = desk.inspector.open.as_ref()?;
    open.value.as_ref()?.pointer(pointer).cloned()
}

#[test]
fn the_sessions_say_who_works_on_what() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    let mut ada = project.agent();
    let Reply::Claimed { claim, .. } = ada.call(Request::Claim {
        what: vec![Pattern::parse("abilities/**").unwrap()]
            .try_into()
            .unwrap(),
        why: text("the spark is too weak"),
        exclusive: false,
    }) else {
        panic!()
    };
    let Reply::TaskAdded { task } = ada.call(Request::AddTask {
        title: text("make the spark hurt"),
        done_when: text("it does 20 damage"),
    }) else {
        panic!()
    };
    ada.call(Request::UpdateTask {
        task: task.clone(),
        state: TaskState::Taken(AgentId("ada".into())),
    });
    ada.set(&format!("{SPARK}#/damage"), json!(20), "too weak");
    pump(&mut desk, &mut link);

    let seats: Vec<_> = desk.sessions.seats().collect();
    let names: Vec<_> = seats.iter().map(|(agent, _)| agent.to_string()).collect();
    assert_eq!(names, ["ada", "mia"]);
    let ada_seat = seats[0].1;
    assert_eq!(ada_seat.role, Role::Author);
    assert_eq!(ada_seat.goal, "tune the spark");
    assert_eq!(ada_seat.claims.len(), 1);
    assert_eq!(
        ada_seat.tasks,
        [(task.clone(), "make the spark hurt".into())]
    );
    assert_eq!(ada_seat.changed, [path(&format!("{SPARK}#/damage"))]);

    ada.call(Request::UpdateTask {
        task,
        state: TaskState::Done,
    });
    ada.call(Request::Release { claim });
    news(&mut desk, &mut link);
    let ada_seat = desk.sessions.seats().next().unwrap().1;
    assert!(ada_seat.claims.is_empty() && ada_seat.tasks.is_empty());

    ada.call(Request::Close {});
    news(&mut desk, &mut link);
    let names: Vec<_> = desk.sessions.seats().map(|(a, _)| a.to_string()).collect();
    assert_eq!(names, ["mia"]);
    link.close();
}

#[test]
fn the_news_links_to_what_it_is_about() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    let mut ada = project.agent();
    let revision = ada.set(&format!("{SPARK}#/damage"), json!(20), "too weak");
    ada.call(Request::Say {
        to: Recipient::Role(Role::Author),
        thread: None,
        text: text("look at the damage"),
        links: vec![Evidence::Value {
            path: path(&format!("{SPARK}#/damage")),
            revision,
        }],
    });
    // After the link's revision, so that following it shows the value as it was.
    ada.set(&format!("{SPARK}#/damage"), json!(25), "still weak");
    pump(&mut desk, &mut link);

    let lines: Vec<_> = desk.news.lines().cloned().collect();
    let said = lines.iter().find(|l| l.what == "to every author").unwrap();
    assert_eq!(said.by.as_deref(), Some("ada"));
    assert_eq!(said.quote.as_deref(), Some("look at the damage"));
    let merged = lines
        .iter()
        .find(|l| l.quote.as_deref() == Some("too weak"));
    let merged = merged.unwrap();
    assert_eq!(merged.targets, [Target::Document(document(SPARK))]);

    // A merged document opens in the inspector.
    desk.go(&merged.targets[0]);
    pump(&mut desk, &mut link);
    assert_eq!(value(&desk, "/damage"), Some(json!(25)));

    // A value opens as it was then.
    let target = said.targets[0].clone();
    assert_eq!(target.label(), format!("{SPARK}#/damage@{}", revision.0));
    desk.go(&target);
    pump(&mut desk, &mut link);
    let followed = desk.inspector.followed.clone().unwrap();
    assert_eq!(
        followed,
        (path(&format!("{SPARK}#/damage")), revision, Some(json!(20)))
    );
    link.close();
}

#[test]
fn a_replay_link_goes_to_its_tick() {
    let mut desk = Desk::new();
    let by = Some(Author {
        agent: AgentId("ada".into()),
        role: Role::Author,
    });
    let played = Event::Played {
        scene: "yard".into(),
        document: Some(path("playtests/burn.json").into()),
        script: ContentHash([1; 32]),
        content: ContentHash([2; 32]),
        revision: Revision(3),
        workspace: None,
        seed: Seed(1),
        ticks: 90,
        hash: StateHash(7),
        failure: Some(Failure {
            step: 2,
            tick: 42,
            message: Untrusted {
                untrusted_text: "hp was 80".into(),
            },
        }),
        reused: false,
        replay: Some(ReplayId("r1".into())),
    };
    let entry = Entry {
        sequence: Sequence(9),
        time: 0,
        by,
        event: played,
    };
    desk.hear(Heard::Entries(vec![entry]));
    let line = desk.news.lines().next().unwrap().clone();
    assert!(line.bad);
    assert_eq!(line.what, "playtest on yard failed at tick 42, step 2");
    assert_eq!(line.quote.as_deref(), Some("hp was 80"));
    let replay = Target::Replay {
        replay: ReplayId("r1".into()),
        tick: 42,
    };
    assert_eq!(
        line.targets,
        [
            Target::Document(document("playtests/burn.json")),
            replay.clone()
        ]
    );
    assert_eq!(replay.label(), "r1#42");
    desk.go(&replay);
    assert_eq!(desk.take_jump(), Some(42));
    assert_eq!(desk.take_jump(), None);
}

/// The line in the news that a person sees for an event of `ada`.
fn news_line(event: Event) -> Line {
    let mut desk = Desk::new();
    let by = Some(Author {
        agent: AgentId("ada".into()),
        role: Role::Author,
    });
    desk.hear(Heard::Entries(vec![Entry {
        sequence: Sequence(9),
        time: 0,
        by,
        event,
    }]));
    desk.news.lines().next().unwrap().clone()
}

#[test]
fn a_conflict_in_the_news_links_to_each_document_once() {
    let clash = |at, by| Clash {
        path: path(at).into(),
        revision: Revision(2),
        by,
    };
    let conflict = |submit: bool| {
        news_line(Event::Conflicted {
            workspace: submit.then(|| WorkspaceId("w1".into())),
            submit,
            base: Revision(1),
            revision: Revision(3),
            clashes: vec![
                clash("abilities/spark.json#/damage", ChangedBy::Outside),
                clash("abilities/spark.json#/name", ChangedBy::Outside),
                clash("abilities/frost.json", ChangedBy::Outside),
            ],
        })
    };
    let line = conflict(false);
    assert!(line.bad);
    assert_eq!(line.by.as_deref(), Some("ada"));
    assert_eq!(
        line.what,
        "an edit conflicts on 3 values: saw revision 1, now 3"
    );
    assert_eq!(
        line.targets,
        [
            Target::Document(document(SPARK)),
            Target::Document(document(FROST))
        ]
    );
    assert_eq!(
        conflict(true).what,
        "a submit conflicts on 3 values: saw revision 1, now 3"
    );
}

#[test]
fn a_playtest_without_a_result_is_bad_news() {
    let unfinished = |why| {
        let line = news_line(Event::Unfinished {
            scene: "yard".into(),
            document: Some(path("playtests/burn.json").into()),
            script: ContentHash([1; 32]),
            content: ContentHash([2; 32]),
            revision: Revision(3),
            workspace: None,
            seed: Seed(1),
            why,
        });
        assert!(line.bad);
        assert_eq!(
            line.targets,
            [Target::Document(document("playtests/burn.json"))]
        );
        (line.what, line.quote)
    };
    assert_eq!(
        unfinished(NoResult::Crashed),
        ("playtest on yard crashed".into(), None)
    );
    assert_eq!(
        unfinished(NoResult::TimedOut { seconds: 30 }),
        ("playtest on yard took longer than 30 seconds".into(), None)
    );
    // The problem quotes the documents, so it isn't part of the editor's own words.
    assert_eq!(
        unfinished(no_game()),
        (
            "playtest on yard found no game in the documents".into(),
            Some("no scene".into())
        )
    );
}

fn no_game() -> NoResult {
    let problem = |text: &str| Untrusted {
        untrusted_text: text.into(),
    };
    NoResult::Unplayable {
        problems: vec![problem("no scene"), problem("no player")],
    }
}

#[test]
fn a_stopped_submit_blames_a_playtest_only_if_one_failed() {
    let stopped = |why| {
        let line = news_line(Event::SubmitStopped {
            workspace: WorkspaceId("w1".into()),
            revision: Revision(3),
            why,
        });
        assert!(line.bad);
        (line.what, line.quote)
    };
    assert_eq!(
        stopped(Stopped::Playtest { why: no_game() }),
        (
            "a submit stopped: its playtest found no game in the documents".into(),
            Some("no scene".into())
        )
    );
    assert_eq!(
        stopped(Stopped::OutOfTime { seconds: 60 }),
        (
            "a submit stopped: its playtests took longer than 60 seconds".into(),
            None
        )
    );
}

#[test]
fn every_event_has_its_own_words() {
    let said = news_line(Event::Said {
        thread: ThreadId("t1".into()),
        to: Recipient::Documents(Pattern::parse("abilities/**").unwrap()),
        message: Untrusted {
            untrusted_text: "look at this".into(),
        },
        links: vec![
            Evidence::Replay {
                replay: ReplayId("r1".into()),
                tick: 5,
            },
            // The editor opens no thread yet, so the line has no link for it.
            Evidence::Thread {
                thread: ThreadId("t1".into()),
            },
        ],
    });
    assert_eq!(said.what, "to whoever works on abilities/**");
    assert_eq!(said.quote.as_deref(), Some("look at this"));
    assert_eq!(
        said.targets,
        [Target::Replay {
            replay: ReplayId("r1".into()),
            tick: 5
        }]
    );
    assert_eq!(
        news_line(Event::Said {
            thread: ThreadId("t1".into()),
            to: Recipient::Agent(AgentId("mia".into())),
            message: Untrusted {
                untrusted_text: "hi".into(),
            },
            links: vec![],
        })
        .what,
        "to mia"
    );

    let outside = news_line(Event::ChangedOutside {
        revision: Revision(4),
        paths: vec![
            path(&format!("{SPARK}#/damage")).into(),
            path(&format!("{SPARK}#/name")).into(),
        ],
    });
    assert_eq!(outside.what, "files changed without the hub, revision 4");
    let spark = Target::Document(document(SPARK));
    assert_eq!(spark.label(), SPARK);
    assert_eq!(outside.targets, std::slice::from_ref(&spark));

    let task = |state| {
        news_line(Event::TaskUpdated {
            task: TaskId("k1".into()),
            state,
        })
        .what
    };
    assert_eq!(task(TaskState::Open), "opened a task again");
    assert_eq!(task(TaskState::Done), "finished a task");
    assert_eq!(task(TaskState::Dropped), "dropped a task");

    let why = |text: &str| Untrusted {
        untrusted_text: text.into(),
    };
    let decided = news_line(Event::Decided {
        decision: DecisionId("d1".into()),
        title: why("sparks stay small"),
        why: why("they are many"),
    });
    assert_eq!(
        (decided.what.as_str(), decided.quote.as_deref()),
        ("decided", Some("sparks stay small"))
    );
    let withdrawn = news_line(Event::Withdrawn {
        decision: DecisionId("d1".into()),
        why: why("they grew"),
    });
    assert_eq!(
        (withdrawn.what.as_str(), withdrawn.quote.as_deref()),
        ("withdrew a decision", Some("they grew"))
    );

    let broken = news_line(Event::Broken {
        thread: ThreadId("t2".into()),
        revisions: vec![Revision(5), Revision(6)],
        problems: vec![Problem {
            path: path(&format!("{SPARK}#/damage")),
            message: "too big".into(),
        }],
        replay: Some(ReplayId("r2".into())),
    });
    assert!(broken.bad);
    assert_eq!(
        broken.what,
        "revisions 5, 6 are valid alone and broken together: too big"
    );
    assert_eq!(
        broken.targets,
        [
            spark,
            Target::Replay {
                replay: ReplayId("r2".into()),
                tick: 0
            }
        ]
    );

    let refused = news_line(Event::Refused {
        request: Asked::Read,
        code: Some(Code::NotFound),
        path: Some(path(FROST).into()),
    });
    assert_eq!(refused.what, "a call was refused");
    assert_eq!(refused.targets, [Target::Document(document(FROST))]);
    assert_eq!(
        news_line(Event::TurnedDown {
            tool: Tool::Edit,
            code: Code::NotAllowed,
        })
        .what,
        "a call was refused"
    );

    let game = Game {
        id: GameId("g1".into()),
        scene: "yard".into(),
        build: ContentHash([1; 32]),
        content: ContentHash([2; 32]),
        seed: Seed(1),
        tick: 0,
        hash: StateHash(7),
        players: 2,
        paused: false,
        replay: ReplayId("r3".into()),
    };
    assert_eq!(
        news_line(Event::GameStarted { game }).what,
        "started g1 on yard"
    );
    assert_eq!(
        news_line(Event::GameEnded {
            game: GameId("g1".into())
        })
        .what,
        "ended g1"
    );
}

#[test]
fn the_news_forgets_the_oldest_lines() {
    let mut desk = Desk::new();
    let entries = (0..1001)
        .map(|n| Entry {
            sequence: Sequence(n),
            time: 0,
            by: None,
            event: Event::Closed,
        })
        .collect();
    desk.hear(Heard::Entries(entries));
    assert_eq!(desk.news.lines().len(), 1000);
    let first = desk.news.lines().next().unwrap();
    assert_eq!((first.sequence, first.by.as_ref()), (Sequence(1), None));
}

#[test]
fn a_change_in_the_inspector_is_an_edit_of_the_hub() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    pump(&mut desk, &mut link);
    assert!(desk.inspector.documents.contains(&path(SPARK)));
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);
    let seen = desk.inspector.open.as_ref().unwrap().revision;

    assert!(desk.change("/damage", json!(20)));
    let asks = desk.take_asks();
    let damage = path(&format!("{SPARK}#/damage"));
    let Ask::Edit(edit) = &asks[0] else {
        panic!("{asks:?}")
    };
    assert_eq!(edit.base, seen);
    assert_eq!(edit.reads, std::slice::from_ref(&damage));
    assert_eq!(
        edit.changes.iter().collect::<Vec<_>>(),
        [&set(&damage.to_string(), json!(20))]
    );
    // Nothing on disk changes before the hub applies it.
    let before = fs::read_to_string(project.root.join(SPARK)).unwrap();
    assert!(before.contains("10"));

    for ask in asks {
        desk.hear(link.answer(ask));
    }
    let Some(inspector::Result::Applied(revision)) = desk.inspector.last.clone() else {
        panic!("{:?}", desk.inspector.last)
    };
    assert!(revision > seen);
    pump(&mut desk, &mut link);
    assert_eq!(value(&desk, "/damage"), Some(json!(20)));
    assert_eq!(desk.inspector.open.as_ref().unwrap().revision, revision);
    // The news says who did it: the person, as an author like any other.
    news(&mut desk, &mut link);
    let line = desk.news.lines().last().unwrap();
    assert_eq!(line.by.as_deref(), Some("mia"));
    // No document, nothing to change.
    let mut empty = Desk::new();
    assert!(!empty.change("/damage", json!(1)));
    link.close();
}

#[test]
fn a_conflict_comes_back_as_it_does_for_an_agent() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);

    // Ada changes it after the person looked, and before they change it.
    let mut ada = project.agent();
    ada.set(&format!("{SPARK}#/damage"), json!(30), "much too weak");
    assert!(desk.change("/damage", json!(20)));
    pump(&mut desk, &mut link);

    let Some(inspector::Result::Conflict(conflicts)) = desk.inspector.last.clone() else {
        panic!("{:?}", desk.inspector.last)
    };
    assert_eq!(conflicts[0].path, path(&format!("{SPARK}#/damage")));
    assert_eq!(conflicts[0].now, Some(json!(30)));
    let ChangedBy::Agent { agent, why } = &conflicts[0].by else {
        panic!()
    };
    assert_eq!(
        (agent.to_string(), why.untrusted_text.as_str()),
        ("ada".into(), "much too weak")
    );
    // The inspector shows the value that won, and the next try works.
    assert_eq!(value(&desk, "/damage"), Some(json!(30)));
    assert!(desk.change("/damage", json!(20)));
    pump(&mut desk, &mut link);
    assert!(matches!(
        desk.inspector.last,
        Some(inspector::Result::Applied(_))
    ));
    link.close();
}

#[test]
fn a_value_changed_while_somebody_types_it_is_a_conflict() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);
    let seen = desk.inspector.open.as_ref().unwrap().revision;
    assert!(desk.start_typing("/damage"));
    desk.typing.as_mut().unwrap().text = "20".into();

    // Ada changes it while the person types, and the inspector shows her value.
    project
        .agent()
        .set(&format!("{SPARK}#/damage"), json!(30), "much too weak");
    news(&mut desk, &mut link);
    assert_eq!(value(&desk, "/damage"), Some(json!(30)));

    // The edit names what the person saw, so the hub reports a conflict.
    assert!(desk.submit());
    let asks = desk.take_asks();
    let Ask::Edit(edit) = &asks[0] else {
        panic!("{asks:?}")
    };
    assert_eq!(edit.base, seen);
    for ask in asks {
        desk.hear(link.answer(ask));
    }
    let Some(inspector::Result::Conflict(conflicts)) = desk.inspector.last.clone() else {
        panic!("{:?}", desk.inspector.last)
    };
    assert_eq!(conflicts[0].now, Some(json!(30)));
    pump(&mut desk, &mut link);
    assert_eq!(value(&desk, "/damage"), Some(json!(30)));
    // The same value again is nothing to send.
    assert!(desk.start_typing("/damage"));
    assert!(!desk.submit());
    link.close();
}

#[test]
fn a_late_read_of_the_last_document_is_dropped() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);

    // A read of the spark that comes before the frost's, and one that comes after.
    desk.open(document(FROST));
    desk.hear(link.answer(Ask::Read(document(SPARK))));
    assert_eq!(value(&desk, "/name"), Some(json!("Spark")));
    pump(&mut desk, &mut link);
    desk.hear(link.answer(Ask::Read(document(SPARK))));
    let open = desk.inspector.open.as_ref().unwrap();
    assert_eq!(open.document, document(FROST));
    assert_eq!(value(&desk, "/damage"), Some(json!(5)));

    // News of the old document asks nothing while the new one is on its way.
    desk.open(document(SPARK));
    desk.take_asks();
    project
        .agent()
        .set(&format!("{FROST}#/damage"), json!(6), "a bit stronger");
    desk.hear(link.answer(Ask::News));
    assert!(!desk.take_asks().contains(&Ask::Read(document(FROST))));
    link.close();
}

#[test]
fn news_of_the_open_document_reads_it_again() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);
    project.agent().set(
        &format!("{SPARK}#/name"),
        json!("Big spark"),
        "a better name",
    );
    news(&mut desk, &mut link);
    assert_eq!(value(&desk, "/name"), Some(json!("Big spark")));
    link.close();
}

#[test]
fn a_refusal_is_shown() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);
    // A revision that the hub hasn't reached.
    let link_ahead = Evidence::Value {
        path: path(&format!("{SPARK}#/damage")),
        revision: Revision(999),
    };
    desk.hear(link.answer(Ask::Follow(link_ahead)));
    assert!(desk.trouble.is_some());
    // The next edit that the hub answers clears it.
    desk.change("/damage", json!(11));
    pump(&mut desk, &mut link);
    assert!(desk.trouble.is_none());
    assert!(Link::open(&Access::Here(project.root.clone()), "nobody", Role::Author).is_err());
    link.close();
}

#[test]
fn the_connection_works_on_its_own_thread_and_says_goodbye() {
    let project = Project::new();
    let connection = Connection::start(project.editor());
    connection.ask(Ask::Documents);
    let mut heard = vec![];
    // News comes too, without being asked.
    while !(heard.iter().any(|h| matches!(h, Heard::Documents(_)))
        && heard.iter().any(|h| matches!(h, Heard::Entries(_))))
    {
        let next = connection.hears(Duration::from_secs(60));
        heard.push(next.unwrap_or_else(|| panic!("only {heard:?}")));
    }
    drop(connection);
    let mut desk = Desk::new();
    let mut link = project.editor();
    pump(&mut desk, &mut link);
    let closed = desk
        .news
        .lines()
        .filter(|l| l.what == "closed a session")
        .count();
    assert_eq!(closed, 1);
    link.close();
}

#[test]
fn typed_values_keep_their_kind() {
    assert_eq!(typed(&json!(1), " 2.5 "), Some(json!(2.5)));
    assert_eq!(typed(&json!(1), "two"), None);
    assert_eq!(typed(&json!(true), "false"), Some(json!(false)));
    assert_eq!(typed(&json!(true), "yes"), None);
    assert_eq!(typed(&json!("a"), " b "), Some(json!(" b ")));
    assert_eq!(typed(&Value::Null, "[1]"), Some(json!([1])));
    let nested = json!({ "a/b": [1, { "c~": null }] });
    let leaves = inspector::leaves(&nested);
    let pointers: Vec<_> = leaves.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(pointers, ["/a~1b/0", "/a~1b/1/c~0"]);
}

/// The panel draws every part without a window.
#[test]
fn the_panel_shows_sessions_news_and_values() {
    let project = Project::new();
    let mut link = project.editor();
    let mut desk = Desk::new();
    let mut ada = project.agent();
    ada.call(Request::Claim {
        what: vec![Pattern::parse("abilities/**").unwrap()]
            .try_into()
            .unwrap(),
        why: text("mine"),
        exclusive: false,
    });
    desk.open(document(SPARK));
    pump(&mut desk, &mut link);
    ada.set(&format!("{SPARK}#/damage"), json!(30), "much too weak");
    desk.change("/damage", json!(20));
    pump(&mut desk, &mut link);
    assert!(desk.start_typing("/name"));

    let context = egui::Context::default();
    let mut shown = String::new();
    for _ in 0..2 {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(600.0, 2000.0),
            )),
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| desk.ui(ui));
        output.textures_delta.clear();
        shown.clear();
        for shape in output.shapes {
            if let egui::Shape::Text(text) = shape.shape {
                shown += text.galley.text();
                shown.push('\n');
            }
        }
    }
    for expected in [
        "ada",
        "claims abilities/**",
        "somebody changed it first",
        "/damage",
        "30",
    ] {
        assert!(shown.contains(expected), "{expected} in {shown}");
    }
    link.close();
}

/// The editor shows the panel next to the run, and a replay link moves the scrubber.
#[test]
fn the_editor_shows_the_hub_and_follows_a_replay_link() {
    let project = Project::new();
    let run = crate::scene::record(3, 60, usize::MAX).unwrap();
    let mut editor = crate::editor::Editor::new(run).with_hub(Connection::start(project.editor()));
    let context = egui::Context::default();
    crate::draw::style(&context, None);
    let end = Instant::now() + Duration::from_secs(20);
    let mut shown = String::new();
    while !shown.contains("opened a session") {
        assert!(Instant::now() < end, "{shown}");
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::Vec2::new(1600.0, 900.0),
            )),
            ..Default::default()
        };
        let mut output = context.run_ui(input, |ui| {
            editor.ui(ui, egui::TextureId::User(0));
        });
        output.textures_delta.clear();
        shown.clear();
        for shape in output.shapes {
            if let egui::Shape::Text(text) = shape.shape {
                shown += text.galley.text();
                shown.push('\n');
            }
        }
    }
    assert!(shown.contains("mia"));
    editor.follow(&Target::Replay {
        replay: ReplayId("r".into()),
        tick: 1000,
    });
    let input = egui::RawInput::default();
    let mut output = context.run_ui(input, |ui| {
        editor.ui(ui, egui::TextureId::User(0));
    });
    output.textures_delta.clear();
    // Past the end of the run, so at its last tick.
    assert_eq!(editor.run().tick(), editor.run().last());
}
