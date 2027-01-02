//! Lets several agents work on one game.
//!
//! [`Hub`] is the core. It takes a [`Call`] and gives a reply, and knows nothing about a network.
//! [`kepler_protocol::hub`] says what each request means. [`Server`] puts it on a local address, and
//! [`Client`] finds it there.
//!
//! **What it keeps.** Everything that happens is one line in `.kepler/local/log.jsonl`. The line is
//! written before any other file, so it decides whether something happened. If the hub stops before
//! it wrote the files, the next hub does it. Tasks and decisions are also files, in
//! `.kepler/tasks` and `.kepler/decisions`. Those belong in git, and the log doesn't: on another
//! machine, a hub starts a new log and finds them. Sessions, their claims and what they read end
//! with the hub. A call of a session that the hub turns down is a small line too, so that a retro
//! can count it: `refused.rs` says what it keeps.
//!
//! The log has what changed in a document, and not each version of all of it. The newest versions are
//! also in memory. `versions.rs` finds the others in the log.
//!
//! [`Past`] reads the log of a project without a hub, or beside one, and changes nothing.
//!
//! **Changes without the hub.** Somebody can edit a file by hand or with git. The hub compares each
//! document with what it knew, whenever it needs one. A change becomes a revision of its own, an
//! [`Event::ChangedOutside`] without an author or a reason, and conflicts like any other. Whoever
//! read or claims that document hears of it. There is nobody to ask, so an agent takes the value as
//! it is now: it reads again, and edits on top of that. The hub never writes over a file that isn't
//! what it expects.
//!
//! **Workspaces.** An agent can fork the project, change its fork with edits that nobody else sees,
//! and merge them as one. `workspace.rs` has the rules.
//!
//! **Playtests.** An agent gives a script, and the hub plays it on the project or on a workspace.
//! The hub knows no game: [`Playtests`] names a program that has one. `playtest.rs`, `players.rs` and
//! `game.rs` have the three parts of this. The playtests of the project itself run before each merge
//! that touches the game, see `submit.rs`. [`Hub`] alone has no players, so it merges without them.
//!
//! **Documents.** The hub reads and writes JSON and YAML, by the end of a file's name. Agents see the
//! same values in both. An edit changes only its own lines of a file, and comments stay. `yaml.rs`
//! says how.
//!
//! **Characters.** A session with the role `player` drives a character in a running game. The hub
//! runs no game itself: [`Stage`] names one, and `stage.rs` says how.
//!
//! **What it can't do yet.** It refuses requests to control running games, and files of other types. It
//! doesn't check schemas or references, so no edit is
//! [`Invalid`](kepler_protocol::edit::Outcome::Invalid). [`Hub::call`] answers a [`Request::Wait`] at once,
//! and refuses a [`Request::Playtest`]. The server does the waiting and has the players. The hub doesn't
//! watch the files, so a change without it is news only once somebody needs that document.

mod access;
mod asked;
mod blocks;
mod client;
mod data;
mod disk;
mod edits;
mod files;
mod game;
mod inbox;
mod links;
mod machine;
mod names;
mod owner;
mod past;
mod patch;
mod paths;
mod players;
mod playtest;
mod private;
mod rate;
mod refused;
mod server;
mod settle;
mod stage;
mod state;
mod submit;
mod talk;
mod timed;
mod tls;
mod tokens;
mod turns;
mod versions;
mod workspace;
mod yaml;

use std::collections::BTreeMap;

use kepler_protocol::{
    AgentId, GameId, Path, Pattern, Sequence, SessionId, Text, VERSION,
    hub::{
        Author, Call, Code, Entry, Event, FromHub, Question, Refusal, Reply, Request, Role, Session,
    },
};
use serde::Deserialize;

pub use access::{Access, Remote, There};
pub use asked::{asked_blocks, is_block_name, refuse_block};
pub use client::{Answer, Client, Trouble};
pub use disk::{Disk, Folder, Kind};
use files::{New, OUTSIDE};
pub use game::{Clock, Game, Instances, Load, World, serve_playtests, unmet};
pub use machine::CONFIG;
pub use past::{Past, WorkspaceChange, WorkspaceStep};
use paths::Paths;
pub use players::{Playtests, Program, Scenes};
pub use private::{open_lock, private_folder, write_private};
pub use rate::Rate;
use refused::About;
pub use server::{Found, Limits, MAX_MESSAGE, Others, Server};
pub use stage::Stage;
use state::{Pending, State, untrusted};
pub use tls::Fingerprint;
pub use tokens::{Token, Tokens};
pub use versions::Known;

const LOG: &str = ".kepler/local/log.jsonl";
const TASKS: &str = ".kepler/tasks";
const DECISIONS: &str = ".kepler/decisions";
/// The most bytes in one text of an agent.
const MAX_TEXT: usize = 8 << 10;
/// The most items in one list of an agent.
const MAX_ITEMS: usize = 256;

/// Answers a [`Request::Look`]. `kepler-audit` reads the log, and it sits above the hub, so the
/// program that runs the hub gives it this.
pub type Looker = Box<dyn FnMut(&Question) -> Result<serde_json::Value, Refusal> + Send>;

/// What the hub needs from the machine. Tests put their own here.
pub trait Host: Send {
    /// Milliseconds since 1970.
    fn now(&mut self) -> u64;
    /// A new id: at most 64 lower case letters, digits and `-`. It must never repeat, not even
    /// after a restart, and be impossible to guess, because a session's id is its key.
    fn id(&mut self) -> String;
}

/// An agent that may open a session.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Member {
    /// At most 64 ASCII letters, digits, `-`, `_`, `.` and `@`.
    pub agent: AgentId,
    pub roles: Vec<Role>,
    /// Where it may write. `*` and `**` don't include names that start with a dot, because tools
    /// find their settings there and some run commands from them. Spell those names out.
    pub writes: Vec<Pattern>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Config {
    pub members: Vec<Member>,
    /// Seconds without a call before a session ends.
    #[serde(default = "ten_minutes")]
    pub lease: u32,
}

fn ten_minutes() -> u32 {
    600
}

/// One project and everybody at work on it.
pub struct Hub {
    disk: Box<dyn Disk>,
    host: Box<dyn Host>,
    config: Config,
    state: State,
    sessions: BTreeMap<SessionId, Live>,
    /// The length of the log file up to its last complete line.
    log_length: u64,
    /// There may be half a line after `log_length`.
    torn: bool,
    /// This hub synced the log's name and its folders.
    log_named: bool,
    /// Files that the log promises and that aren't written yet.
    pending: Vec<Pending>,
    /// The log doesn't say yet that the last files are written.
    unmarked: bool,
    /// Of old playtests.
    results: playtest::Results,
    looker: Option<Looker>,
    stage: Option<Box<dyn Stage>>,
}

struct Live {
    session: Session,
    last_call: u64,
    /// Its inbox starts after this.
    told: Sequence,
    /// The news of its next brief start after this.
    news: Sequence,
    briefed: bool,
    /// Somebody called with its id, so somebody has it.
    used: bool,
    /// How many of its playtests run or wait. It isn't silent as long as there is one.
    playing: u32,
    reads: Paths,
    /// The game and the character that it drives.
    drives: Option<(GameId, String)>,
}

impl Live {
    fn author(&self) -> Author {
        Author {
            agent: self.session.agent.clone(),
            role: self.session.role,
        }
    }
}

fn refuse<T>(code: Code, message: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal {
        code,
        message: message.into(),
    })
}

fn unsupported<T>() -> Result<T, Refusal> {
    refuse(Code::Unsupported, "this hub can't do that yet")
}

fn check_text(text: &Text) -> Result<(), Refusal> {
    if text.as_str().len() > MAX_TEXT {
        return refuse(
            Code::BadRequest,
            format!("a text has at most {MAX_TEXT} bytes. Write less, or link to it"),
        );
    }
    Ok(())
}

fn check_count(count: usize) -> Result<(), Refusal> {
    if count > MAX_ITEMS {
        return refuse(
            Code::BadRequest,
            format!("a list has at most {MAX_ITEMS} items. Send several requests"),
        );
    }
    Ok(())
}

/// The value that the hub reads in the text of a document, as an agent gets it. `None` if it can't
/// read it.
#[must_use]
pub fn read_document(doc: &str, text: &str) -> Option<serde_json::Value> {
    data::parse(doc, text)
}

/// The text that the hub writes for a new document with this value. `None` if it can't.
#[must_use]
pub fn write_document(doc: &str, value: &serde_json::Value) -> Option<String> {
    data::render(doc, None, value).ok()
}

/// Agents see each other's names without a mark, so a name must not have room for a message.
#[must_use]
pub fn is_name(agent: &AgentId) -> bool {
    let allowed = |b: u8| b.is_ascii_alphanumeric() || b"-_.@".contains(&b);
    (1..=64).contains(&agent.0.len()) && agent.0.bytes().all(allowed)
}

/// Whether this can be the id of a task or a decision, and so the name of its file.
fn is_id(id: &str) -> bool {
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    (1..=64).contains(&id.len())
        && id.bytes().all(allowed)
        && Path::parse(&format!("{DECISIONS}/{id}.json")).is_ok()
}

impl Hub {
    /// Opens a project and finishes what an earlier hub couldn't.
    ///
    /// # Errors
    /// If the disk fails, a member's name isn't allowed, or one of the hub's own files is damaged.
    /// The message says which.
    pub fn open(disk: Box<dyn Disk>, host: Box<dyn Host>, config: Config) -> Result<Self, Refusal> {
        let good = |m: &Member| is_name(&m.agent) && m.agent.0 != OUTSIDE;
        if !config.members.iter().all(good) {
            return refuse(Code::BadRequest, "the name of a member isn't allowed");
        }
        let mut hub = Self {
            disk,
            host,
            config,
            state: State::default(),
            sessions: BTreeMap::new(),
            log_length: 0,
            torn: false,
            log_named: false,
            pending: vec![],
            unmarked: false,
            results: playtest::Results::default(),
            looker: None,
            stage: None,
        };
        hub.load()?;
        hub.finish()?;
        hub.close_old_sessions()?;
        hub.sync_notes()?;
        Ok(hub)
    }

    /// Answers each [`Request::Look`] with `looker`. Without one, the hub refuses them.
    pub fn answer_looks(&mut self, looker: Looker) {
        self.looker = Some(looker);
    }

    /// Lets sessions with the role `player` drive characters in the games of `stage`. Without one,
    /// the hub refuses that.
    pub fn play_on(&mut self, stage: Box<dyn Stage>) {
        self.stage = Some(stage);
    }

    /// Handles one call. The reply is always a [`FromHub::Reply`].
    pub fn call(&mut self, call: Call) -> FromHub {
        let (result, inbox) = match self.prepare(call.session.as_ref(), &call.request) {
            Err(refusal) => (Err(refusal), vec![]),
            Ok(None) => match self.open_session(call.request) {
                Err(refusal) => (Err(refusal), vec![]),
                Ok(session) => {
                    let inbox = self.take_inbox(&session.id, session.cursor);
                    (Ok(Reply::Opened { session }), inbox)
                }
            },
            Ok(Some(id)) => self.serve(&id, call.request),
        };
        FromHub::Reply {
            id: call.id,
            result,
            inbox,
        }
    }

    /// Refuses a call for a reason that this hub alone doesn't know. Its session hears its news.
    fn refuse_call(&mut self, call: &Call, code: Code, why: &str) -> FromHub {
        let result = match self.prepare(call.session.as_ref(), &call.request) {
            Ok(Some(session)) => {
                let about = About::of(&call.request);
                return self.answer(call.id, &session, about, |_| refuse(code, why));
            }
            Ok(None) => refuse(code, why),
            Err(refusal) => Err(refusal),
        };
        FromHub::Reply {
            id: call.id,
            result,
            inbox: vec![],
        }
    }

    /// Gives the session of a call, or `None` if it opens one.
    fn prepare(
        &mut self,
        session: Option<&SessionId>,
        request: &Request,
    ) -> Result<Option<SessionId>, Refusal> {
        self.finish()?;
        let now = self.host.now();
        self.close_silent_sessions(now)?;
        self.forget_old_workspaces(now);
        if matches!(request, Request::Open { .. }) {
            return Ok(None);
        }
        let Some(live) = session.and_then(|id| self.sessions.get_mut(id)) else {
            return refuse(
                Code::NoSession,
                "there is no such session, or its lease ran out. Open a new one",
            );
        };
        live.last_call = now;
        live.used = true;
        let id = live.session.id.clone();
        // It calls again, so it got the reply before.
        self.has_heard(&id);
        Ok(Some(id))
    }

    fn serve(&mut self, id: &SessionId, request: Request) -> (Result<Reply, Refusal>, Vec<Entry>) {
        let end = self.state.end();
        // `Wait` returns what comes after its cursor, so its inbox has only what is before.
        let until = match request {
            Request::Wait { after, .. } => after.min(end),
            _ => end,
        };
        let inbox = self.take_inbox(id, until);
        let is_brief = matches!(request, Request::Brief {});
        let about = About::of(&request);
        let result = self.handle(id, request);
        self.log_refused(id, about, &result);
        // Not there any more after `Close`.
        if let Some(live) = self.sessions.get_mut(id)
            && live.briefed
            && !is_brief
        {
            live.news = end;
        }
        (result, inbox)
    }

    fn check_role(&self, id: &SessionId, request: &Request) -> Result<(), Refusal> {
        let role = self.sessions[id].session.role;
        let allowed = match request {
            Request::Edit { .. }
            | Request::Fork {}
            | Request::Submit { .. }
            | Request::Settle { .. }
            | Request::Claim { .. }
            | Request::Decide { .. } => matches!(role, Role::Author | Role::Coordinator),
            Request::AddTask { .. }
            | Request::AskBlock { .. }
            | Request::UpdateTask { .. }
            | Request::Look { .. } => role != Role::Player,
            // It is for adding a block, which is an edit.
            Request::ReadBlock { .. } => matches!(role, Role::Author | Role::Coordinator),
            Request::Drive { .. } | Request::Sense {} | Request::Act { .. } => role == Role::Player,
            _ => true,
        };
        if !allowed {
            return refuse(Code::NotAllowed, "the role of this session can't do that");
        }
        Ok(())
    }

    fn handle(&mut self, id: &SessionId, request: Request) -> Result<Reply, Refusal> {
        self.check_role(id, &request)?;
        let by = self.sessions[id].author();
        match request {
            // `call` handles it.
            Request::Open { .. } => refuse(Code::Internal, "a session can't open another one"),
            Request::Close {} => self.close(id).map(|()| Reply::Done),
            Request::Brief {} => self.brief(id),
            Request::Wait { after, .. } => self.wait(id, after),
            Request::Log { after, limit } => self.log(after, limit),
            Request::Read { paths, workspace } => self.read(id, &paths, workspace.as_ref()),
            Request::Follow { link, after } => self.follow(&link, after),
            Request::List {
                documents,
                workspace,
            } => self.list(id, &documents, workspace.as_ref()),
            Request::Edit { edit, workspace } => self.edit(id, &edit, workspace.as_ref()),
            Request::Claim {
                what,
                why,
                exclusive,
            } => self.claim(id, &what, &why, exclusive),
            Request::Release { claim } => self.release(id, claim),
            Request::Say {
                to,
                thread,
                text,
                links,
            } => self.say(id, to, thread, &text, links),
            Request::AddTask { title, done_when } => self.add_task(id, by, &title, &done_when),
            Request::AskBlock { name, why } => self.ask_block(id, by, &name, &why),
            Request::UpdateTask { task, state } => self.update_task(id, by, &task, state),
            Request::Decide { title, why } => self.decide(id, by, &title, &why),
            Request::Fork {} => self.fork(id),
            Request::Submit {
                workspace,
                why,
                links,
            } => self.submit(id, &workspace, &why, &links),
            Request::Discard { workspace } => self.discard(id, workspace),
            Request::Settle {
                workspace,
                base,
                paths,
            } => self.settle(id, &workspace, base, &paths),
            Request::Playtest { .. } => refuse(Code::Unsupported, "this hub has no game to play"),
            Request::ReadText {
                document,
                workspace,
            } => self.read_text(id, &document, workspace.as_ref()),
            Request::Scenes { .. } => {
                refuse(Code::Unsupported, "this hub has no game, so no scenes")
            }
            Request::ReadFile { .. }
            | Request::Upload { .. }
            | Request::Withdraw { .. }
            | Request::Games {}
            | Request::Control { .. } => unsupported(),
            Request::Drive { game, character } => self.drive(id, game, character),
            Request::Sense {} => self.sense(id),
            Request::Act { action } => self.act(id, &action),
            Request::Look { question } => self.answer_look(&question),
            Request::ReadBlock { registry, name } => self.read_block(&registry, &name),
            Request::TurnedDown { tool, code } => self.turned_down(id, by, tool, code),
        }
    }

    fn stage(&mut self) -> Result<&mut dyn Stage, Refusal> {
        match &mut self.stage {
            Some(stage) => Ok(stage.as_mut()),
            None => refuse(Code::Unsupported, "this hub runs no game to play in"),
        }
    }

    fn drive(&mut self, id: &SessionId, game: GameId, character: String) -> Result<Reply, Refusal> {
        let wanted = (game, character);
        let others = self.sessions.iter().filter(|(other, _)| *other != id);
        if others
            .into_iter()
            .any(|(_, live)| live.drives.as_ref() == Some(&wanted))
        {
            return refuse(
                Code::Claimed,
                "another session drives that character. Pick another one",
            );
        }
        let deadline = self.stage()?.drive(&wanted.0, &wanted.1)?;
        let live = self.sessions.get_mut(id).expect("the caller's session");
        live.drives = Some(wanted);
        Ok(Reply::Driving { deadline })
    }

    fn driven(&self, id: &SessionId) -> Result<(GameId, String), Refusal> {
        match &self.sessions[id].drives {
            Some(driven) => Ok(driven.clone()),
            None => refuse(
                Code::BadRequest,
                "this session drives no character. Drive one first",
            ),
        }
    }

    fn sense(&mut self, id: &SessionId) -> Result<Reply, Refusal> {
        let (game, character) = self.driven(id)?;
        let (tick, sight) = self.stage()?.sense(&game, &character)?;
        Ok(Reply::Sensed { tick, sight })
    }

    fn act(&mut self, id: &SessionId, action: &serde_json::Value) -> Result<Reply, Refusal> {
        let (game, character) = self.driven(id)?;
        if action.to_string().len() > MAX_TEXT {
            return refuse(
                Code::BadRequest,
                format!("an action has at most {MAX_TEXT} bytes"),
            );
        }
        let tick = self.stage()?.act(&game, &character, action)?;
        Ok(Reply::Acted { tick })
    }

    fn answer_look(&mut self, question: &Question) -> Result<Reply, Refusal> {
        let Some(looker) = &mut self.looker else {
            return refuse(
                Code::Unsupported,
                "this hub can't read its log for others. `kepler hub serve` can",
            );
        };
        let answer = looker(question)?;
        if serde_json::to_vec(&answer).map_or(true, |json| json.len() > data::MAX_BYTES) {
            return refuse(
                Code::BadRequest,
                "the answer is too large to send. Run `kepler audit` or `kepler retro` where the \
                 hub runs",
            );
        }
        Ok(Reply::Looked { answer })
    }

    fn open_session(&mut self, request: Request) -> Result<Session, Refusal> {
        let Request::Open {
            version,
            agent,
            role,
            goal,
        } = request
        else {
            return refuse(Code::Internal, "expected a request to open a session");
        };
        if version != VERSION {
            return refuse(
                Code::Version,
                format!("this hub speaks version {VERSION} of the protocol"),
            );
        }
        let member = self.member(&agent);
        if !member.is_some_and(|m| m.roles.contains(&role)) {
            return refuse(
                Code::NotAllowed,
                "this hub doesn't expect that agent in that role. Ask the owner to add it",
            );
        }
        check_text(&goal)?;
        let id = SessionId(self.new_id()?);
        // It gets what came since its last call. An agent that is new here gets the messages that
        // already wait for it, and not the whole history.
        let end = self.state.end();
        let last = self.state.told.get(&agent).copied();
        let told = last.unwrap_or_else(|| self.state.first_message_to(&agent).unwrap_or(end));
        let by = Author {
            agent: agent.clone(),
            role,
        };
        // Goes into the log with the session. If the hub stops before the agent's next edit or
        // message, the brief after that still has all that came since.
        self.state.told.entry(agent.clone()).or_insert(told);
        let opened = Event::Opened {
            goal: untrusted(&goal),
        };
        self.commit(New::by(&id, by, opened))?;
        let session = Session {
            id: id.clone(),
            agent,
            role,
            goal: goal.into(),
            lease: self.config.lease,
            cursor: self.state.end(),
        };
        // Also what its workspaces rest on: news about that matters before a submit.
        let mut reads = Paths::default();
        let mine = self.state.workspaces.values();
        for workspace in mine.filter(|workspace| workspace.agent == session.agent) {
            reads.extend(workspace.touched.iter().cloned());
        }
        let live = Live {
            session: session.clone(),
            last_call: self.host.now(),
            told,
            news: last.unwrap_or(end),
            briefed: false,
            used: false,
            playing: 0,
            reads,
            drives: None,
        };
        self.sessions.insert(id, live);
        Ok(session)
    }

    fn close(&mut self, id: &SessionId) -> Result<(), Refusal> {
        let by = self.sessions[id].author();
        let held = self.state.claims.iter();
        let mut events: Vec<_> = held
            .filter(|held| held.from.as_ref() == Some(id))
            .map(|held| Event::Released {
                claim: held.claim.id.clone(),
            })
            .collect();
        events.push(Event::Closed);
        self.commit(New {
            entries: events.into_iter().map(|e| (Some(by.clone()), e)).collect(),
            from: Some(id.clone()),
            ..New::default()
        })?;
        self.has_heard(id);
        self.sessions.remove(id);
        Ok(())
    }

    /// Ends a session if nobody can have its id: its client went away and nobody ever used it.
    fn abandon(&mut self, id: &SessionId) -> Result<(), Refusal> {
        if self.sessions.get(id).is_none_or(|live| live.used) {
            return Ok(());
        }
        self.finish()?;
        self.close(id)
    }

    fn close_silent_sessions(&mut self, now: u64) -> Result<(), Refusal> {
        let lease = u64::from(self.config.lease) * 1000;
        let silent =
            |live: &&Live| live.playing == 0 && now.saturating_sub(live.last_call) >= lease;
        let ids: Vec<_> = self.sessions.values().filter(silent).collect();
        let ids: Vec<_> = ids
            .into_iter()
            .map(|live| live.session.id.clone())
            .collect();
        ids.iter().try_for_each(|id| self.close(id))
    }

    /// Nobody has the key of a session from before the restart.
    fn close_old_sessions(&mut self) -> Result<(), Refusal> {
        let released = self.state.claims.iter().map(|held| {
            let claim = held.claim.id.clone();
            (Some(held.by.clone()), Event::Released { claim })
        });
        let closed = self.state.open.iter();
        let closed = closed.map(|by| (Some(by.clone()), Event::Closed));
        let entries: Vec<_> = released.chain(closed).collect();
        if entries.is_empty() {
            return Ok(());
        }
        self.commit(New {
            entries,
            ..New::default()
        })
    }

    fn member(&self, agent: &AgentId) -> Option<&Member> {
        self.config.members.iter().find(|m| m.agent == *agent)
    }

    fn new_id(&mut self) -> Result<String, Refusal> {
        let id = self.host.id();
        if is_id(&id) {
            return Ok(id);
        }
        refuse(Code::Internal, "the hub's source of ids is broken")
    }
}
