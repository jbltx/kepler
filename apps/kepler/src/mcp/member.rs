//! The agent that this process works for: its session with the hub, and its news.

use std::{
    cell::Cell,
    fs::File,
    io,
    sync::{Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use kepler_hub::{Access, Client, Trouble};
use kepler_protocol::{
    AgentId, Path, Sequence, SessionId, Text,
    edit::Outcome,
    hub::{self, Code, Entry, Link, Question, Refusal, Reply, Request, Role},
};

use super::{
    blocks::{self, Order},
    fields, text,
    tools::Tool,
};
use crate::{
    audit,
    hub::{Line, open_session},
    seat::Seat,
    show::quote,
    workspace::{self, Inside},
};

/// A wait asks the hub again after this, so it notices soon that nobody wants its answer.
const SLICE: Duration = Duration::from_secs(5);

/// What a tool gives back, before anybody knows whether the client still wants it.
#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub failed: bool,
    pub news: Vec<Entry>,
    /// The session that got the news, and how far they go in the log.
    pub heard: Option<(SessionId, Sequence)>,
    /// Entries that `text` shows already.
    pub told: Vec<Sequence>,
    /// This process refused the call, so the hub never saw it.
    pub turned_down: bool,
}

impl Answer {
    fn with(mut self, failed: bool) -> Self {
        self.failed = failed;
        self
    }

    pub fn failed(why: impl Into<String>) -> Self {
        Self {
            text: why.into() + "\n",
            failed: true,
            ..Self::default()
        }
    }

    /// A call that this process refused itself.
    pub fn turned_down(why: impl Into<String>) -> Self {
        Self {
            turned_down: true,
            ..Self::failed(why)
        }
    }
}

pub struct Member {
    hub: Access,
    pub agent: AgentId,
    place: Mutex<Place>,
}

#[derive(Default)]
struct Place {
    /// Keeps other `kepler mcp` of the same agent out.
    lock: Option<File>,
    session: Option<SessionId>,
}

const NO_SESSION: &str = "you have no session. Call `start` first";
const ENDED: &str = "your session ended, and your claims with it: you were silent for too long, or \
                     the hub started again. Nothing was done. Call `start` again, and claim again \
                     what you still work on";
const TAKEN: &str = "another program opened a session as this agent, which ended yours. Nothing was \
                     done. Tell the user. Two agents can't share a name";

fn describe_trouble(trouble: &Trouble) -> String {
    match trouble {
        Trouble::NoHub => "no hub runs for this project. Nothing was done. Ask the user to run \
                           `kepler hub serve` there, then try again"
            .into(),
        Trouble::Away(why) => format!(
            "the hub can't be reached. Nothing was done. Try again later. The reason: {}",
            quote(why)
        ),
        Trouble::Refused(why) => format!(
            "the hub doesn't let you in, so nothing was done. Trying again won't help. Tell the \
             user. The reason: {}",
            quote(why)
        ),
        // It can hold words of whatever answered.
        Trouble::Broken(why) => format!(
            "the hub went away before it answered, so this may have happened or not. Look with \
             `brief` or `read` before you repeat it. The reason: {}",
            quote(why)
        ),
    }
}

impl Member {
    pub fn new(hub: Access, agent: AgentId) -> Self {
        Self {
            hub,
            agent,
            place: Mutex::default(),
        }
    }

    fn place(&self) -> MutexGuard<'_, Place> {
        self.place.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn session(&self) -> Option<SessionId> {
        self.place().session.clone()
    }

    /// Runs any tool but `wait`.
    pub fn run(&self, tool: Tool) -> Answer {
        let done = match tool {
            Tool::Start { role, goal } => self.start(role, goal),
            Tool::Read {
                paths,
                revision: None,
                from,
            } => self.ask_inside(
                Request::Read {
                    paths,
                    workspace: None,
                },
                from,
            ),
            Tool::Read {
                paths,
                revision: Some(revision),
                from,
            } => self.ask(from, |client, session| {
                let mut values = Vec::new();
                let mut inbox = Vec::new();
                for path in paths.iter() {
                    let link = Link::Value {
                        path: path.clone(),
                        revision,
                    };
                    let (result, news) = client.call(
                        Some(session),
                        Request::Follow {
                            link,
                            after: Sequence(0),
                        },
                    )?;
                    inbox.extend(news);
                    match result {
                        Ok(Reply::Values { values: found, .. }) => values.extend(found),
                        Ok(other) => return Ok(((Ok(other), inbox), None)),
                        Err(refusal) => return Ok(((Err(at(path, refusal)), inbox), None)),
                    }
                }
                Ok(((Ok(Reply::Values { revision, values }), inbox), None))
            }),
            Tool::Ask(request) => self.ask_inside(request, 0),
            Tool::Fields { kind, at } => Ok(fields::describe(&kind, &at).map_or_else(
                Answer::turned_down,
                |text| Answer {
                    text,
                    ..Answer::default()
                },
            )),
            Tool::Audit(target, what) => Ok(self.look(Some(&target), Question::Audit { what })),
            Tool::Retro => Ok(self.look(None, Question::Retro {})),
            Tool::Block(order) => Ok(self.block(order)),
            Tool::Wait(_) => Err("`wait` has its own thread".into()),
        };
        done.unwrap_or_else(Answer::failed)
    }

    /// Reads the log of a hub on this machine. One on another machine reads its own, in a session.
    fn look(&self, target: Option<&kepler_audit::Target>, question: Question) -> Answer {
        if let Access::Here(project) = &self.hub {
            let looked = audit::look(project, target);
            return Answer {
                text: text::long(looked.text),
                failed: looked.failed,
                ..Answer::default()
            };
        }
        let Some(session) = self.session() else {
            return Answer::failed(
                "a hub on another machine answers this in a session. Call `start` first",
            );
        };
        let mut client = match self.hub.connect() {
            Ok(client) => client,
            Err(trouble) => return Answer::failed(describe_trouble(&trouble)),
        };
        let request = Request::Look {
            question: question.clone(),
        };
        let (result, inbox) = match client.call(Some(&session), request) {
            Ok(answer) => answer,
            Err(trouble) => return Answer::failed(describe_trouble(&trouble)),
        };
        let mut answer = match result {
            Ok(Reply::Looked { answer }) => match audit::looked(&question, answer) {
                Ok(looked) => Answer {
                    text: text::long(looked),
                    ..Answer::default()
                },
                Err(why) => Answer::failed(why),
            },
            Ok(_) => Answer::failed(blocks::ODD),
            Err(refusal) => Answer::failed(self.refused(&session, refusal)),
        };
        answer.news = inbox;
        self.add_news(&mut answer, &mut client, session);
        answer
    }

    /// Ends the last session of this agent, and holds everybody off until the new one is known.
    fn start(&self, role: Role, goal: Text) -> Result<Answer, String> {
        let mut place = self.place();
        // Before the lock, so that a project without a hub gets no files.
        drop(self.hub.connect().map_err(|e| describe_trouble(&e))?);
        if place.lock.is_none() {
            let lock = Seat::lock_server(self.hub.folder(), &self.agent).map_err(|e| failed(&e))?;
            place.lock = Some(lock.ok_or_else(|| {
                format!(
                    "another `kepler mcp` works as {} right now. Tell the user: each agent needs \
                     a name of its own in `.kepler/hub.json`, and `kepler mcp --as <name>`",
                    self.agent
                )
            })?);
        }
        let opened = open_session(&self.hub, &self.agent, role, goal);
        let (result, inbox) = opened.map_err(|e| e.1)?;
        let session = match result {
            Ok(Reply::Opened { session }) => session,
            Ok(_) => return Err("the hub gave an answer that doesn't fit".into()),
            Err(refusal) => return Err(refusal.message),
        };
        place.session = Some(session.id);
        drop(place);

        let mut answer = self.run(Tool::Ask(Request::Brief {}));
        let start = format!(
            "you work here as {} now. The session ends after {} seconds without a call.\n",
            self.agent, session.lease
        );
        answer.text.insert_str(0, &start);
        answer.news.extend(inbox);
        Ok(answer)
    }

    /// Adds or updates a block with one edit, in the workspace that the agent is in.
    fn block(&self, order: Order) -> Answer {
        let Some(session) = self.session() else {
            return Answer::failed(NO_SESSION);
        };
        let current = self.seat(&session).and_then(|seat| seat.workspace);
        let mut news = vec![];
        // The hub logs its own refusals.
        let from_hub = Cell::new(false);
        let to_hub = |why: String| {
            from_hub.set(true);
            why
        };
        let planned = blocks::not_a_project(self.hub.folder());
        let planned = planned.and_then(|()| {
            let client = self.hub.connect();
            client.map_err(|e| to_hub(describe_trouble(&e)))
        });
        let planned = planned.and_then(|mut client| {
            let mut ask = |request: Request| {
                let (result, inbox) = client
                    .call(Some(&session), request)
                    .map_err(|e| to_hub(describe_trouble(&e)))?;
                news.extend(inbox);
                result.map_err(|refusal| to_hub(self.refused(&session, refusal)))
            };
            let seen = blocks::read(&mut ask, current.as_ref())?;
            // A hub on this machine has the same folders.
            let through =
                matches!(self.hub, Access::There(_)).then_some(&mut ask as &mut blocks::Ask);
            blocks::plan(order, &seen, self.hub.folder(), through)
        });
        let mut answer = match planned {
            Ok((Some(edit), said)) => {
                let edited = self.ask_inside(
                    Request::Edit {
                        edit,
                        workspace: None,
                    },
                    0,
                );
                let mut answer = edited.unwrap_or_else(Answer::failed);
                let head = if answer.failed {
                    "nothing of the block was applied:\n".into()
                } else {
                    said
                };
                answer.text.insert_str(0, &head);
                answer
            }
            Ok((None, said)) => self.fail(said).with(false),
            Err(why) => Answer {
                turned_down: !from_hub.get(),
                ..self.fail(why)
            },
        };
        news.append(&mut answer.news);
        answer.news = news;
        answer
    }

    /// Asks in the workspace that the agent is in. Long strings in the answer start at byte `from`.
    fn ask_inside(&self, mut request: Request, from: usize) -> Result<Answer, String> {
        let session = self.session().ok_or(NO_SESSION)?;
        // If another program has the seat, the hub refuses the session.
        let current = self.seat(&session).and_then(|seat| seat.workspace);
        if let Err(why) = workspace::aim(&mut request, current.as_ref()) {
            return Ok(Answer::turned_down(why));
        }
        let mut unsaved = None;
        let inside = Inside::new(&request, current.as_ref());
        let answer = self.ask(from, |client, session| {
            let ((mut result, inbox), inside) =
                workspace::call(client, session, request.clone(), inside)?;
            let (project, agent) = (self.hub.folder(), &self.agent);
            let saved = workspace::follow(project, agent, current.as_ref(), &request, &mut result);
            unsaved = saved.err();
            Ok(((result, inbox), inside))
        })?;
        if let Some(e) = unsaved {
            return Err(failed(&e));
        }
        Ok(answer)
    }

    /// Asks the hub, and also for the news.
    fn ask<'a>(
        &self,
        from: usize,
        ask: impl FnOnce(
            &mut Client,
            &SessionId,
        ) -> Result<(kepler_hub::Answer, Option<Inside<'a>>), Trouble>,
    ) -> Result<Answer, String> {
        let session = self.session().ok_or(NO_SESSION)?;
        let mut client = self.hub.connect().map_err(|e| describe_trouble(&e))?;
        let ((result, inbox), inside) =
            ask(&mut client, &session).map_err(|e| describe_trouble(&e))?;
        let mut answer = match result {
            Ok(reply) => {
                let (text, told) = text::reply(&reply, inside, from);
                Answer {
                    text,
                    failed: match &reply {
                        Reply::Edited { outcome } => !matches!(outcome, Outcome::Applied { .. }),
                        Reply::Played { report, .. } => !report.failures.is_empty(),
                        Reply::Unplayable { .. } => true,
                        _ => false,
                    },
                    told,
                    ..Answer::default()
                }
            }
            Err(refusal) => Answer::failed(self.refused(&session, refusal)),
        };
        answer.news = inbox;
        self.add_news(&mut answer, &mut client, session);
        Ok(answer)
    }

    /// An error that the hub never saw. It brings the news like any other result.
    pub fn fail(&self, why: String) -> Answer {
        let mut answer = Answer::failed(why);
        if let Some(session) = self.session()
            && let Ok(mut client) = self.hub.connect()
        {
            self.add_news(&mut answer, &mut client, session);
        }
        answer
    }

    /// Tells the hub about a call that this process turned down, so that a retro counts it. Then
    /// the answer brings the news like any other. Without a session nobody vouches for the call.
    pub fn report(&self, tool: Option<hub::Tool>, mut answer: Answer) -> Answer {
        if !answer.turned_down {
            return answer;
        }
        let Some(session) = self.session() else {
            return answer;
        };
        let Ok(mut client) = self.hub.connect() else {
            return answer;
        };
        if let Some(tool) = tool {
            let code = Code::BadRequest;
            let turned = Request::TurnedDown { tool, code };
            // An older hub refuses it. The agent's answer stays what it was.
            if let Ok((_, inbox)) = client.call(Some(&session), turned) {
                answer.news.extend(inbox);
            }
        }
        if answer.heard.is_none() {
            self.add_news(&mut answer, &mut client, session);
        }
        answer
    }

    /// The hub gives each inbox once, also if the client doesn't want that result any more. But what
    /// comes after the cursor comes until it was shown.
    fn add_news(&self, answer: &mut Answer, client: &mut Client, session: SessionId) {
        let Ok(after) = self.cursor(&session) else {
            return;
        };
        let wait = Request::Wait { after, seconds: 0 };
        if let Ok((Ok(Reply::Entries { entries, next }), inbox)) = client.call(Some(&session), wait)
        {
            answer.news.extend(inbox);
            answer.news.extend(entries);
            answer.heard = Some((session, next));
        }
    }

    fn cursor(&self, session: &SessionId) -> Result<Sequence, String> {
        let seat = Seat::load(self.hub.folder(), &self.agent).map_err(|e| failed(&e))?;
        let mine = seat.filter(|seat| seat.session == *session);
        mine.map(|seat| seat.cursor).ok_or_else(|| TAKEN.into())
    }

    /// Says it in the words of the tools.
    fn refused(&self, session: &SessionId, refusal: Refusal) -> String {
        if refusal.code != Code::NoSession {
            return format!("refused: {}", refusal.message);
        }
        let why = self
            .cursor(session)
            .map_or_else(|why| why, |_| ENDED.into());
        let mut place = self.place();
        if place.session.as_ref() == Some(session) {
            place.session = None;
        }
        why
    }

    /// Waits until there is news, or nobody wants it.
    ///
    /// `give` gets each answer. It returns `false` if another result showed all of it by then.
    pub fn wait(
        &self,
        seconds: u32,
        is_cancelled: impl Fn() -> bool,
        mut give: impl FnMut(Answer, bool) -> bool,
    ) {
        let end = Instant::now() + Duration::from_secs(seconds.into());
        let Some(session) = self.session() else {
            give(Answer::failed(NO_SESSION), true);
            return;
        };
        while !is_cancelled() {
            let until = end.min(Instant::now() + SLICE);
            let asked = self.cursor(&session).map(|after| {
                let answer = Line::new(&self.hub, until).wait(&session, after);
                (answer, after)
            });
            let is_last = Instant::now() >= end;
            let answer = match asked {
                Err(why) => Answer::failed(why),
                Ok((Err(trouble), _)) if is_last || matches!(trouble, Trouble::Refused(_)) => {
                    Answer::failed(describe_trouble(&trouble))
                }
                // Maybe the next hub is there soon.
                Ok((Err(_), _)) => continue,
                Ok((Ok(((Err(refusal), _), _)), _)) => {
                    Answer::failed(self.refused(&session, refusal))
                }
                Ok((Ok(((Ok(reply), mut news), _)), after)) => {
                    let next = match reply {
                        Reply::Entries { entries, next } => {
                            news.extend(entries);
                            next
                        }
                        _ => after,
                    };
                    Answer {
                        news,
                        heard: Some((session.clone(), next)),
                        ..Answer::default()
                    }
                }
            };
            let is_over = answer.failed || is_last;
            if give(answer, is_over) || is_over {
                return;
            }
        }
    }

    /// `None` if another program has the seat of this agent.
    pub fn seat(&self, session: &SessionId) -> Option<Seat> {
        let seat = Seat::load(self.hub.folder(), &self.agent).ok().flatten();
        seat.filter(|seat| seat.session == *session)
    }

    /// The client has these entries. If this fails, some come again.
    pub fn remember(&self, session: &SessionId, shown: &[Entry], cursor: Sequence) {
        let saved = Seat::remember(self.hub.folder(), &self.agent, session, shown, Some(cursor));
        if let Err(e) = saved {
            eprintln!("can't remember what the agent heard: {e}");
        }
    }

    /// Ends the session of this process. Not one that another program opened since.
    pub fn leave(&self) {
        let mut place = self.place();
        if let Some(session) = place.session.take()
            && let Ok(mut client) = self.hub.connect()
        {
            let _ = client.call(Some(&session), Request::Close {});
        }
    }
}

fn failed(e: &io::Error) -> String {
    format!("the files of the hub's agents can't be used: {e}")
}

fn at(path: &Path, refusal: Refusal) -> Refusal {
    let message = format!("{}: {}", quote(&path.to_string()), refusal.message);
    Refusal {
        code: refusal.code,
        message,
    }
}
