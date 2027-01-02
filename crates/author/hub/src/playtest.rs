//! Playtests: what a script runs on, and what becomes of its result.
//!
//! The hub gathers the documents of the game as the project or a workspace has them, and gives them
//! to a [player](crate::players). Meanwhile it goes on with other calls. A result enters the log when
//! it is there, with the revision that it ran on.
//!
//! **Equal runs.** The engine is deterministic, so the same script on the same documents gives the
//! same result. The hub keeps results by a hash of these. They end with the hub, because the next one
//! may come with another build of the engine.
//!
//! The same documents are those with the same names and the same text, to the byte. The hub may read
//! the same values in two texts that differ, but only the game knows whether it does too. So a new
//! comment runs a playtest again.

use std::collections::{BTreeMap, VecDeque};

use kepler_protocol::{
    ContentHash, Path, Pattern, Revision, Seed, SessionId, WorkspaceId,
    hub::{
        Asked, Author, Call, Code, Event, FromHub, NoResult, Refusal, Reply, Request, Scene,
        Untrusted,
    },
    playtest::{Report, Script, Step},
};
use sha2::{Digest, Sha256};

use crate::{
    Hub, Playtests, data,
    edits::documents as names_of,
    files::New,
    game::{Clock, Order, Played, Seen},
    refuse,
    refused::About,
};

/// Ten minutes of a game.
const MAX_TICKS: u64 = 10 * 60 * 60;
/// The most bytes of a script as JSON.
const MAX_SCRIPT: usize = 256 << 10;
/// The most bytes in the documents of a game.
const MAX_DOCUMENTS: usize = 16 << 20;
/// What the hub keeps of old results.
const MAX_RESULTS: usize = 256;
const MAX_RESULT_BYTES: usize = 32 << 20;

/// A playtest that has to run.
pub(crate) struct Run {
    call: u64,
    session: SessionId,
    pub by: Author,
    pub order: Order,
    script: ContentHash,
    pub revision: Revision,
    workspace: Option<WorkspaceId>,
    /// Has the script, if it didn't come with the call.
    pub document: Option<Path>,
}

/// What somebody wants to play, on documents that he has.
pub(crate) struct Wanted {
    pub key: Key,
    pub script: Script,
    pub document: Option<Path>,
    pub revision: Revision,
    pub workspace: Option<WorkspaceId>,
}

pub(crate) enum Begun {
    /// It is refused, or its result was known.
    Answered(FromHub),
    Run(Run),
}

/// What decides a result.
#[derive(Clone, PartialEq)]
pub(crate) struct Key {
    pub scene: String,
    pub content: ContentHash,
    pub script: ContentHash,
    pub seed: Seed,
}

impl Run {
    pub fn key(&self) -> Key {
        Key {
            scene: self.order.scene.clone(),
            content: self.order.content,
            script: self.script,
            seed: self.order.seed,
        }
    }
}

/// The one that somebody used last is at the end.
#[derive(Default)]
pub(crate) struct Results(VecDeque<(Key, usize, Seen)>);

impl Results {
    fn get(&mut self, key: &Key) -> Option<Seen> {
        let at = self.0.iter().position(|(known, ..)| known == key)?;
        let found = self.0.remove(at)?;
        let seen = found.2.clone();
        self.0.push_back(found);
        Some(seen)
    }

    fn put(&mut self, key: Key, seen: Seen) {
        let mut room = MAX_RESULT_BYTES;
        if self.get(&key).is_some() || !data::fits(&seen, &mut room) {
            return;
        }
        self.0.push_back((key, MAX_RESULT_BYTES - room, seen));
        while self.0.len() > MAX_RESULTS
            || self.0.iter().map(|(_, size, _)| size).sum::<usize>() > MAX_RESULT_BYTES
        {
            self.0.pop_front();
        }
    }
}

fn hash<'a>(parts: impl IntoIterator<Item = &'a str>) -> ContentHash {
    let mut hash = Sha256::new();
    for part in parts {
        // With its length, so that no two lists of parts look the same.
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    ContentHash(hash.finalize().into())
}

/// Which documents a game has: their names and their texts, to the byte.
pub(crate) fn content_of(texts: &BTreeMap<String, String>) -> ContentHash {
    hash(texts.iter().flat_map(|(doc, text)| [&**doc, &**text]))
}

/// A name goes into the log without a mark, so it must not have room for a message.
fn is_scene(name: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-_.".contains(&b);
    (1..=64).contains(&name.len()) && name.bytes().all(allowed)
}

pub(crate) fn check_script(script: &Script) -> Result<ContentHash, Refusal> {
    let mut clock = Clock::default();
    let mut total = 0;
    for (i, step) in script.steps().iter().enumerate() {
        match step {
            Step::Advance(advance) => total = clock.advance(advance.advance).unwrap_or(u64::MAX),
            Step::Set(_) | Step::Observe(_) | Step::Expect(_) => {}
            Step::Save(_) | Step::Load(_) | Step::Destroy(_) | Step::Unload(_) => {
                return refuse(
                    Code::Unsupported,
                    format!(
                        "steps[{i}]: a playtest has only `set`, `advance`, `observe` and `expect` yet"
                    ),
                );
            }
        }
    }
    if total > MAX_TICKS {
        let most = MAX_TICKS / 60;
        return refuse(
            Code::BadRequest,
            format!("a playtest runs at most {most} seconds of the game"),
        );
    }
    match serde_json::to_string(script) {
        Ok(text) if text.len() <= MAX_SCRIPT => Ok(hash([&*text])),
        _ => {
            let most = MAX_SCRIPT >> 10;
            refuse(Code::BadRequest, format!("a script has at most {most} KiB"))
        }
    }
}

impl Hub {
    /// Answers a [`Request::Scenes`]: the game says which documents hold a scene.
    pub(crate) fn scenes(&mut self, call: Call, game: &Playtests) -> FromHub {
        let session = match self.prepare(call.session.as_ref(), &call.request) {
            Ok(Some(session)) => session,
            Ok(None) => return self.call(call),
            Err(refusal) => {
                return FromHub::Reply {
                    id: call.id,
                    result: Err(refusal),
                    inbox: vec![],
                };
            }
        };
        let about = About::of(&call.request);
        let Request::Scenes { workspace } = call.request else {
            return self.answer(call.id, &session, about, |_| {
                refuse(Code::Internal, "expected a request for the scenes")
            });
        };
        self.answer(call.id, &session, about, |hub| {
            let (revision, texts) = hub.texts(&session, &game.documents, workspace.as_ref())?;
            let mut scenes = Vec::new();
            for (doc, text) in &texts {
                let Ok(document) = Path::parse(doc) else {
                    continue;
                };
                // Others can't be played, so they aren't scenes here.
                let names = (game.scenes)(doc, text)
                    .into_iter()
                    .filter(|name| is_scene(name));
                scenes.extend(names.map(|name| Scene {
                    name,
                    document: document.clone(),
                }));
            }
            Ok(Reply::Scenes {
                revision,
                scenes,
                playtests: game.scene.clone(),
            })
        })
    }

    /// Gets everything ready for a [`Request::Playtest`].
    pub(crate) fn begin_playtest(&mut self, call: Call, documents: &Pattern) -> Begun {
        let id = call.id;
        let session = match self.prepare(call.session.as_ref(), &call.request) {
            Ok(Some(session)) => session,
            Ok(None) => return Begun::Answered(self.call(call)),
            Err(refusal) => {
                return Begun::Answered(FromHub::Reply {
                    id,
                    result: Err(refusal),
                    inbox: vec![],
                });
            }
        };
        let run = match self.run_of(id, &session, call.request, documents) {
            Ok(run) => run,
            Err(refusal) => {
                return Begun::Answered(self.answer(
                    id,
                    &session,
                    About::new(Asked::Playtest),
                    |_| Err(refusal),
                ));
            }
        };
        if let Some(seen) = self.known_result(&run) {
            return Begun::Answered(self.log_result(run, seen.report, true));
        }
        self.start_playing(&session);
        Begun::Run(run)
    }

    fn run_of(
        &mut self,
        call: u64,
        id: &SessionId,
        request: Request,
        documents: &Pattern,
    ) -> Result<Run, Refusal> {
        let Request::Playtest {
            scene,
            script,
            workspace,
        } = request
        else {
            return refuse(Code::Internal, "expected a request for a playtest");
        };
        if !is_scene(&scene) {
            return refuse(
                Code::BadRequest,
                "the name of a scene has 1 to 64 letters, digits and `-_.` here",
            );
        }
        let hashed = check_script(&script)?;
        let (revision, texts) = self.texts(id, documents, workspace.as_ref())?;
        let key = Key {
            scene,
            content: content_of(&texts),
            script: hashed,
            // Always the same one, so that an equal playtest is one that already ran.
            seed: script.seed().unwrap_or(Seed(0)),
        };
        let wanted = Wanted {
            key,
            script,
            document: None,
            revision,
            workspace,
        };
        Ok(self.run_with(call, id, wanted, &texts))
    }

    pub(crate) fn run_with(
        &self,
        call: u64,
        id: &SessionId,
        wanted: Wanted,
        documents: &BTreeMap<String, String>,
    ) -> Run {
        let Key {
            scene,
            content,
            script,
            seed,
        } = wanted.key;
        Run {
            call,
            session: id.clone(),
            by: self.sessions[id].author(),
            script,
            revision: wanted.revision,
            workspace: wanted.workspace,
            document: wanted.document,
            order: Order {
                scene,
                content,
                documents: documents.clone(),
                seed,
                script: wanted.script,
            },
        }
    }

    /// The texts of some documents, as the project or a workspace has them.
    pub(crate) fn texts(
        &mut self,
        id: &SessionId,
        documents: &Pattern,
        workspace: Option<&WorkspaceId>,
    ) -> Result<(Revision, BTreeMap<String, String>), Refusal> {
        if let Some(workspace) = workspace {
            self.workspace(id, workspace)?;
        }
        let mut paths = self.matching(documents, None)?;
        let known = self.state.names().filter_map(|name| Path::parse(name).ok());
        paths.extend(known);
        let is_wanted = |path: &Path| documents.matches(path) && data::is_data(path);
        paths.retain(is_wanted);
        self.sync(&names_of(&paths), false)?;
        let workspace = match workspace {
            Some(name) => {
                self.catch_up(id, name)?;
                Some(self.workspace(id, name)?)
            }
            None => None,
        };
        // It can have documents that nobody else has.
        let changes = workspace.iter().flat_map(|workspace| &workspace.changes);
        let changed = changes.map(|change| change.path().clone());
        // Those come first: of two spellings of a name, `documents` takes the last.
        paths.splice(..0, changed.filter(is_wanted));
        let mut texts = BTreeMap::new();
        let mut room = MAX_DOCUMENTS;
        for doc in names_of(&paths) {
            let Some(text) = self.text(&doc, workspace)? else {
                continue;
            };
            let Some(left) = room.checked_sub(text.len()) else {
                let most = MAX_DOCUMENTS >> 20;
                let why = format!("the documents of the game have more than {most} MiB");
                return refuse(Code::BadRequest, why);
            };
            room = left;
            texts.insert(doc, text);
        }
        let revision = workspace.map_or(self.state.revision, |workspace| workspace.base);
        Ok((revision, texts))
    }

    /// Ends a playtest. Its session may be gone by now.
    pub(crate) fn end_playtest(&mut self, run: Run, played: Result<Played, Refusal>) -> FromHub {
        self.stop_playing(&run.session);
        let refusal = match played {
            Ok(Played::Report(seen)) => {
                self.results.put(run.key(), seen.clone());
                return self.log_result(run, seen.report, false);
            }
            Ok(Played::Unplayable(problems)) => {
                let revision = run.revision;
                let problems = problems.into_iter();
                let problems = problems.map(|untrusted_text| Untrusted { untrusted_text });
                let problems = problems.collect();
                return self.answer(run.call, &run.session, About::new(Asked::Playtest), |_| {
                    Ok(Reply::Unplayable { revision, problems })
                });
            }
            // It only quotes the script, which is the caller's own.
            Ok(Played::Refused(message)) => Refusal {
                code: Code::BadRequest,
                message,
            },
            Err(refusal) => refusal,
        };
        self.answer(run.call, &run.session, About::new(Asked::Playtest), |_| {
            Err(refusal)
        })
    }

    /// What an equal playtest gave.
    pub(crate) fn known_result(&mut self, run: &Run) -> Option<Seen> {
        self.results.get(&run.key())
    }

    /// Ends a playtest whose result came from an equal one while it waited.
    pub(crate) fn end_reused(&mut self, run: Run, report: Report) -> FromHub {
        self.stop_playing(&run.session);
        self.log_result(run, report, true)
    }

    /// A session doesn't end while something of it plays.
    pub(crate) fn start_playing(&mut self, session: &SessionId) {
        if let Some(live) = self.sessions.get_mut(session) {
            live.playing += 1;
        }
    }

    pub(crate) fn stop_playing(&mut self, session: &SessionId) {
        if let Some(live) = self.sessions.get_mut(session) {
            live.playing -= 1;
            // It was at work all the time, so it has a whole lease again.
            live.last_call = self.host.now();
        }
    }

    fn log_result(&mut self, run: Run, report: Report, reused: bool) -> FromHub {
        self.answer(run.call, &run.session, About::new(Asked::Playtest), |hub| {
            hub.log_played(&run, &report, reused)?;
            Ok(Reply::Played {
                revision: run.revision,
                reused,
                report,
            })
        })
    }

    pub(crate) fn log_played(
        &mut self,
        run: &Run,
        report: &Report,
        reused: bool,
    ) -> Result<(), Refusal> {
        let event = Event::Played {
            scene: run.order.scene.clone(),
            document: run.document.clone().map(Into::into),
            script: run.script,
            content: run.order.content,
            revision: run.revision,
            workspace: run.workspace.clone(),
            seed: report.seed,
            ticks: report.ticks,
            hash: report.hash,
            failure: report.failures.first().cloned(),
            reused,
            replay: None,
        };
        self.commit_run(run, event)
    }

    /// Logs a playtest that gave no result, so that an audit sees it too.
    pub(crate) fn log_unfinished(&mut self, run: &Run, why: NoResult) -> Result<(), Refusal> {
        let event = Event::Unfinished {
            scene: run.order.scene.clone(),
            document: run.document.clone().map(Into::into),
            script: run.script,
            content: run.order.content,
            revision: run.revision,
            workspace: run.workspace.clone(),
            seed: run.order.seed,
            why,
        };
        self.commit_run(run, event)
    }

    /// The first time, with the script if no document has it.
    fn commit_run(&mut self, run: &Run, event: Event) -> Result<(), Refusal> {
        let is_new = run.document.is_none() && !self.state.scripts.contains_key(&run.script);
        self.commit(New {
            script: is_new.then(|| run.order.script.clone()),
            ..New::by(&run.session, run.by.clone(), event)
        })
    }

    /// Keeps and logs what a playtest of a submit gave. The submit has its own answer.
    pub(crate) fn note_playtest(&mut self, run: &Run, played: &Played) -> Result<(), Refusal> {
        let Played::Report(seen) = played else {
            return Ok(());
        };
        self.results.put(run.key(), seen.clone());
        self.log_played(run, &seen.report, false)
    }

    /// Answers a call that began earlier, with the news up to now.
    pub(crate) fn answer(
        &mut self,
        id: u64,
        session: &SessionId,
        about: About,
        result: impl FnOnce(&mut Self) -> Result<Reply, Refusal>,
    ) -> FromHub {
        let end = self.state.end();
        let is_open = self.sessions.contains_key(session);
        let inbox = if is_open {
            self.take_inbox(session, end)
        } else {
            vec![]
        };
        let result = result(self);
        self.log_refused(session, about, &result);
        if let Some(live) = self.sessions.get_mut(session)
            && live.briefed
        {
            live.news = end;
        }
        FromHub::Reply { id, result, inbox }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicU64, Ordering::SeqCst},
    };

    use kepler_protocol::{AgentId, StateHash, Text, VERSION, hub::Role};
    use serde_json::json;

    use super::*;
    use crate::{Config, Folder, Host, Member};

    #[derive(Clone, Default)]
    struct Clock(Arc<AtomicU64>, u64);

    impl Host for Clock {
        fn now(&mut self) -> u64 {
            self.0.load(SeqCst)
        }

        fn id(&mut self) -> String {
            self.1 += 1;
            format!("id-{}", self.1)
        }
    }

    struct Project(std::path::PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Leases of 10 seconds.
    fn hub() -> (Hub, Clock, Project) {
        let name = format!("kepler-playtest-{}", crate::private::secret().unwrap());
        let project = Project(std::env::temp_dir().join(name));
        std::fs::create_dir(&project.0).unwrap();
        let ada = Member {
            agent: AgentId("ada".into()),
            roles: vec![Role::Author],
            writes: vec![],
        };
        let config = Config {
            members: vec![ada],
            lease: 10,
        };
        let clock = Clock::default();
        let disk = Box::new(Folder::open(&project.0).unwrap());
        let hub = Hub::open(disk, Box::new(clock.clone()), config).unwrap();
        (hub, clock, project)
    }

    fn call(hub: &mut Hub, session: Option<&SessionId>, request: Request) -> Reply {
        let session = session.cloned();
        match hub.call(Call {
            id: 1,
            session,
            request,
        }) {
            FromHub::Reply { result, .. } => result.unwrap(),
            other @ FromHub::Logged { .. } => panic!("{other:?}"),
        }
    }

    fn join(hub: &mut Hub) -> SessionId {
        let open = Request::Open {
            version: VERSION,
            agent: AgentId("ada".into()),
            role: Role::Author,
            goal: Text::new("a goal").unwrap(),
        };
        match call(hub, None, open) {
            Reply::Opened { session } => session.id,
            other => panic!("{other:?}"),
        }
    }

    fn begin(hub: &mut Hub, session: &SessionId, seconds: u32) -> Begun {
        let script = json!({ "steps": [{ "advance": seconds }] });
        let call = Call {
            id: 7,
            session: Some(session.clone()),
            request: Request::Playtest {
                scene: "Field".into(),
                script: serde_json::from_value(script).unwrap(),
                workspace: None,
            },
        };
        hub.begin_playtest(call, &Pattern::parse("game/**").unwrap())
    }

    fn run(hub: &mut Hub, session: &SessionId, seconds: u32) -> Run {
        match begin(hub, session, seconds) {
            Begun::Run(run) => run,
            Begun::Answered(answer) => panic!("{answer:?}"),
        }
    }

    /// The result for one of two such projects says nothing about the other, though the hub may read
    /// the same values in both.
    #[test]
    fn only_the_same_files_share_a_result() {
        let (mut hub, _, project) = hub();
        let ada = join(&mut hub);
        let game = project.0.join("game");
        std::fs::create_dir(&game).unwrap();
        let mut content = |files: &[(&str, &str)]| {
            for (name, text) in files {
                std::fs::write(game.join(name), text).unwrap();
            }
            let content = run(&mut hub, &ada, 1).order.content;
            for (name, _) in files {
                std::fs::remove_file(game.join(name)).unwrap();
            }
            content
        };
        for (one, other) in [
            // Several documents, and an array of them.
            ("a: 1\n---\na: 2\n", "- a: 1\n- a: 2\n"),
            ("a: 1\n---\nnull\n", "[{ a: 1 }, null]\n"),
            // An empty document, and one that is written.
            ("a: 1\n---\n", "a: 1\n---\n~\n"),
            // Scalars that YAML 1.1 and 1.2 read differently.
            ("a: on", "a: 'on'"),
            ("a: yes", "a: true"),
            ("a: 010", "a: 10"),
            ("a: 1e3", "a: 1000.0"),
            ("a: 0o17", "a: 15"),
            // Forms of a number, also one that a double can't hold.
            ("a: 1", "a: 1.0"),
            ("a: 0", "a: -0.0"),
            ("a: 9007199254740993", "a: 9007199254740992"),
            ("a: 18446744073709551616", "a: 18446744073709551615"),
            ("a: 1\nb: 2", "b: 2\na: 1"),
        ] {
            let (one, other) = ([("a.yaml", one)], [("a.yaml", other)]);
            assert_eq!(content(&one), content(&one));
            assert_ne!(content(&one), content(&other), "{one:?} {other:?}");
        }
        // The name decides the format, and the order of the files.
        let (x, y) = (r#"{"a":1e16}"#, r#"{"a":2}"#);
        for (one, other) in [
            (vec![("a.json", x)], vec![("a.yaml", x)]),
            (vec![("a.json", x)], vec![("b.json", x)]),
            (
                vec![("a.json", x), ("a.yaml", y)],
                vec![("a.json", y), ("a.yaml", x)],
            ),
            (
                vec![("a.json", x), ("a.yaml", y)],
                vec![("a.yaml", x), ("a.yml", y)],
            ),
        ] {
            assert_ne!(content(&one), content(&other), "{one:?} {other:?}");
        }
    }

    /// The hub can't say what these mean, so it neither plays them nor looks for a result.
    #[test]
    fn files_that_the_hub_cannot_read_have_no_result() {
        let (mut hub, _, project) = hub();
        let ada = join(&mut hub);
        let file = project.0.join("game/a.yaml");
        std::fs::create_dir(project.0.join("game")).unwrap();
        std::fs::write(&file, "a: 1\nb: 1\n").unwrap();
        let playing = run(&mut hub, &ada, 1);
        hub.end_playtest(playing, Ok(Played::Report(report(1))));
        for text in [
            "a: 1\na: 1\nb: 1\n",
            "a: &x 1\nb: *x\n",
            "a: !!int 1\nb: 1\n",
            "# empty\n",
        ] {
            std::fs::write(&file, text).unwrap();
            let Begun::Answered(FromHub::Reply { result, .. }) = begin(&mut hub, &ada, 1) else {
                panic!("it would play {text}")
            };
            assert_eq!(result.unwrap_err().code, Code::BadRequest, "{text}");
        }
    }

    fn report(size: usize) -> Seen {
        let report = Report {
            seed: Seed(0),
            ticks: 60,
            hash: StateHash(5),
            observations: [("a".into(), json!("x".repeat(size)))].into(),
            failures: vec![],
            replay: None,
        };
        Seen {
            report,
            misses: vec![],
        }
    }

    fn is_played(answer: &FromHub) -> bool {
        let FromHub::Reply { id: 7, result, .. } = answer else {
            return false;
        };
        matches!(result, Ok(Reply::Played { .. }))
    }

    #[test]
    fn a_session_lives_as_long_as_its_playtest() {
        let (mut hub, clock, _project) = hub();
        let ada = join(&mut hub);
        let playing = run(&mut hub, &ada, 1);
        clock.0.fetch_add(60_000, SeqCst);
        // Any call ends silent sessions, such as that of somebody who comes in.
        join(&mut hub);
        assert!(hub.sessions.contains_key(&ada));
        let played = Ok(Played::Report(report(1)));
        assert!(is_played(&hub.end_playtest(playing, played)));
        // From here on, it has a whole lease again.
        clock.0.fetch_add(9_000, SeqCst);
        join(&mut hub);
        assert!(hub.sessions.contains_key(&ada));
        clock.0.fetch_add(1_000, SeqCst);
        join(&mut hub);
        assert!(!hub.sessions.contains_key(&ada));
    }

    #[test]
    fn a_session_lives_on_if_its_playtest_waited_for_an_equal_one() {
        let (mut hub, clock, _project) = hub();
        let ada = join(&mut hub);
        let (first, second) = (run(&mut hub, &ada, 1), run(&mut hub, &ada, 1));
        hub.end_playtest(first, Ok(Played::Report(report(1))));
        clock.0.fetch_add(60_000, SeqCst);
        let known = hub.known_result(&second).unwrap();
        assert!(is_played(&hub.end_reused(second, known.report)));
        join(&mut hub);
        assert!(hub.sessions.contains_key(&ada));
    }

    #[test]
    fn a_result_is_logged_also_if_its_session_closed() {
        let (mut hub, _, _project) = hub();
        let ada = join(&mut hub);
        let playing = run(&mut hub, &ada, 1);
        call(&mut hub, Some(&ada), Request::Close {});
        let played = Ok(Played::Report(report(1)));
        assert!(is_played(&hub.end_playtest(playing, played)));
        let last = &hub.state.log.last().unwrap().entry;
        assert!(matches!(last.event, Event::Played { reused: false, .. }));
        assert_eq!(last.by.as_ref().unwrap().agent.0, "ada");
    }

    #[test]
    fn a_result_of_a_crash_is_not_kept() {
        let (mut hub, _, _project) = hub();
        let ada = join(&mut hub);
        let end = hub.state.end();
        for played in [
            refuse(Code::Internal, "it crashed"),
            Ok(Played::Refused("x".into())),
            Ok(Played::Unplayable(vec!["x".into()])),
        ] {
            let playing = run(&mut hub, &ada, 1);
            assert!(!is_played(&hub.end_playtest(playing, played)));
        }
        // Only the two refusals are in the log.
        let after = hub.state.after(end).iter().map(|line| &line.entry.event);
        let codes: Vec<_> = after
            .map(|event| match event {
                Event::Refused { code, .. } => *code,
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(codes, [Some(Code::Internal), Some(Code::BadRequest)]);
        assert_eq!(hub.sessions[&ada].playing, 0);
    }

    #[test]
    fn old_results_make_room() {
        let (mut hub, _, _project) = hub();
        let ada = join(&mut hub);
        let mut play = |seconds, size| match begin(&mut hub, &ada, seconds) {
            Begun::Answered(answer) => is_played(&answer),
            Begun::Run(run) => {
                hub.end_playtest(run, Ok(Played::Report(report(size))));
                false
            }
        };
        let many = u32::try_from(MAX_RESULTS).unwrap();
        for i in 0..many {
            assert!(!play(i, 1));
        }
        assert!(play(0, 1));
        assert!(!play(many, 1));
        assert!(play(0, 1), "somebody used it since");
        assert!(!play(1, 1), "this was the oldest");
        // By their size too.
        play(500, MAX_RESULT_BYTES / 2);
        assert!(play(0, 1));
        play(501, MAX_RESULT_BYTES / 2);
        assert!(!play(500, 1));
    }
}
