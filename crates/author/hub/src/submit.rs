//! A submit in a project that has playtests: they all run on the merged result first.
//!
//! The merged result is the workspace on top of the newest revision, so it is what a playtest in that
//! workspace plays. The hub goes on with other calls while the playtests run. After each of them it
//! looks at everything again: if the project moved on and the game is another one now, the playtests
//! run on that one too. If every playtest passed on exactly what is there now, the submit applies in
//! the same step, so nothing can come in between.
//!
//! An `edit` in the project itself has no such check. So in a project with playtests, the hub refuses
//! one that touches the game or its playtests.

use std::{
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use kepler_protocol::{
    ContentHash, Path, Revision, Seed, SessionId, Text, WorkspaceId,
    edit::{Change, Edit, Outcome, Problem},
    hub::{
        Asked, Code, Event, FromHub, Link, NoResult, Refusal, Reply, Request, Stopped, Untrusted,
    },
    playtest::Script,
};

use crate::{
    Hub, data,
    files::New,
    game::{Miss, Played},
    owner::Job,
    players::{AT_ONCE, Playtests},
    playtest::{Key, Run, Wanted, check_script, content_of},
    refuse,
    refused::About,
};

/// Nothing merges after this. The client waits for two minutes, and what it doesn't hear of must not
/// happen. The hub keeps the results, so the next try goes on from there.
const PATIENCE: Duration = Duration::from_secs(60);
/// How often the game may change under a submit until its author has to try again.
const MAX_CONTENTS: usize = 5;
const MAX_PROBLEMS: usize = 20;

/// A submit whose playtests run.
pub(crate) struct Submit {
    pub id: u64,
    call: u64,
    session: SessionId,
    reply: Sender<FromHub>,
    workspace: WorkspaceId,
    why: Text,
    links: Vec<Link>,
    until: Instant,
    /// Each playtest that ended, and what wasn't as expected.
    done: Vec<(Key, Vec<Miss>)>,
    running: Vec<Key>,
    contents: Vec<ContentHash>,
    /// It logged that it stopped.
    stopped: bool,
}

pub(crate) enum Next {
    /// The submit ends with this.
    Answer(Result<Reply, Refusal>),
    Merge(New),
    Play(Box<Run>),
    Wait,
}

impl Miss {
    /// Leads to the value in the script, because whoever wants the new result changes it there.
    fn problem(&self, script: &Path) -> Problem {
        // Not each key can be in a path. The failure still counts.
        let at = Path::parse(&format!("{}#{}", script.doc(), self.at));
        Problem {
            path: at.unwrap_or_else(|_| script.clone()),
            message: self.message.clone(),
        }
    }
}

/// A problem with a playtest, whose text can quote the project.
fn unplayable(revision: Revision, doc: &str, problems: Vec<String>) -> Reply {
    let problems = problems.into_iter().map(|problem| Untrusted {
        untrusted_text: format!("{doc}: {problem}"),
    });
    Reply::Unplayable {
        revision,
        problems: problems.collect(),
    }
}

/// An error of the hub about a playtest that isn't the caller's own script.
fn about(doc: &str, refusal: Refusal) -> Refusal {
    Refusal {
        message: format!("{doc}: {}. Nothing was merged", refusal.message),
        ..refusal
    }
}

/// The hub can't tell which playtests there are. That must not look as if there were none.
fn unknown(game: &Playtests, end: &str, refusal: Refusal) -> Refusal {
    let scripts = game.scripts.as_str();
    Refusal {
        message: format!(
            "the hub can't get the playtests in {scripts}, and the game must pass them: {}. {end}",
            refusal.message
        ),
        ..refusal
    }
}

impl Submit {
    /// Remembers what a playtest gave. Some results end the submit at once.
    pub fn ended(&mut self, run: &Run, played: &Result<Played, Refusal>) -> Option<Next> {
        let key = run.key();
        self.running.retain(|running| *running != key);
        let doc = run.document.as_ref().map_or("", Path::doc);
        let answer = match played {
            Ok(Played::Report(result)) => {
                self.done.push((key, result.misses.clone()));
                return None;
            }
            // The documents are the problem here, and not this playtest.
            Ok(Played::Unplayable(problems)) => Ok(Reply::Unplayable {
                revision: run.revision,
                problems: problems
                    .iter()
                    .map(|problem| Untrusted {
                        untrusted_text: problem.clone(),
                    })
                    .collect(),
            }),
            Ok(Played::Refused(why)) => Ok(unplayable(run.revision, doc, vec![why.clone()])),
            Err(refusal) => Err(about(doc, refusal.clone())),
        };
        Some(Next::Answer(answer))
    }

    /// Answers the client, and merges first if that is what comes next.
    pub fn end(self, hub: &mut Hub, next: Next) {
        hub.stop_playing(&self.session);
        let answer = hub.answer(
            self.call,
            &self.session,
            About::new(Asked::Submit).stopped(self.stopped),
            |hub| match next {
                Next::Merge(new) => {
                    hub.commit(new)?;
                    let revision = hub.state.revision;
                    Ok(Reply::Edited {
                        outcome: Outcome::Applied { revision },
                    })
                }
                Next::Answer(answer) => answer,
                Next::Play(_) | Next::Wait => refuse(Code::Internal, "the submit didn't end"),
            },
        );
        // An error means that the client is gone.
        let _ = self.reply.send(answer);
    }
}

/// The submits that wait for playtests.
#[derive(Default)]
pub(crate) struct Submits {
    all: Vec<Submit>,
    last: u64,
}

impl Submits {
    /// Takes a [`Request::Submit`].
    pub fn take(&mut self, hub: &mut Hub, job: Job) -> Option<u64> {
        let Job { call, reply } = job;
        let refused = |result| FromHub::Reply {
            id: call.id,
            result: Err(result),
            inbox: vec![],
        };
        let session = match hub.prepare(call.session.as_ref(), &call.request) {
            Ok(Some(session)) => session,
            Ok(None) => return None,
            Err(refusal) => {
                let _ = reply.send(refused(refusal));
                return None;
            }
        };
        let allowed = hub.check_role(&session, &call.request);
        let Request::Submit {
            workspace,
            why,
            links,
        } = call.request
        else {
            return None;
        };
        let is_double = self.all.iter().any(|other| other.workspace == workspace);
        let allowed = allowed.and_then(|()| {
            hub.check_links(&links)?;
            // Nobody learns here whether somebody else has it.
            hub.workspace(&session, &workspace)?;
            if is_double {
                let why = "this workspace is already on its way: its playtests run. Wait for that";
                return refuse(Code::BadRequest, why);
            }
            Ok(())
        });
        if let Err(refusal) = allowed {
            let _ = reply.send(
                hub.answer(call.id, &session, About::new(Asked::Submit), |_| {
                    Err(refusal)
                }),
            );
            return None;
        }
        hub.start_playing(&session);
        self.last += 1;
        self.all.push(Submit {
            id: self.last,
            call: call.id,
            session,
            reply,
            workspace,
            why,
            links,
            until: Instant::now() + PATIENCE,
            done: vec![],
            running: vec![],
            contents: vec![],
            stopped: false,
        });
        Some(self.last)
    }

    /// Takes the result of a playtest of a submit, which may be gone by now. `lost` says why it
    /// has none.
    pub fn ended(
        &mut self,
        hub: &mut Hub,
        id: u64,
        run: &Run,
        played: &Result<Played, Refusal>,
        lost: Option<&NoResult>,
    ) {
        let Some(i) = self.all.iter().position(|submit| submit.id == id) else {
            return;
        };
        if let Some(mut next) = self.all[i].ended(run, played) {
            let mut submit = self.all.remove(i);
            if let Some(lost) = lost
                && let Err(refusal) = hub.log_stopped(
                    &mut submit,
                    run.revision,
                    Stopped::Playtest { why: lost.clone() },
                )
            {
                next = Next::Answer(Err(refusal));
            }
            submit.end(hub, next);
        }
    }

    /// A playtest in the queue doesn't have to run any more, because an equal one did.
    pub fn not_needed(&mut self, id: u64, run: &Run) {
        for submit in self.all.iter_mut().filter(|submit| submit.id == id) {
            submit.running.retain(|running| *running != run.key());
        }
    }

    /// Goes on with a submit. Returns the playtests that have to run now, or `None` if it ended.
    pub fn go_on(&mut self, hub: &mut Hub, id: u64, game: &Playtests) -> Option<Vec<Run>> {
        let mut runs = Vec::new();
        while let Some(i) = self.all.iter().position(|submit| submit.id == id) {
            match hub.next_of(&mut self.all[i], game) {
                Next::Wait => return Some(runs),
                Next::Play(run) => runs.push(*run),
                end => self.all.remove(i).end(hub, end),
            }
        }
        None
    }
}

impl Hub {
    fn next_of(&mut self, submit: &mut Submit, game: &Playtests) -> Next {
        let next = self.find_next(submit, game);
        next.unwrap_or_else(|refusal| Next::Answer(Err(refusal)))
    }

    fn find_next(&mut self, submit: &mut Submit, game: &Playtests) -> Result<Next, Refusal> {
        let (id, workspace) = (&submit.session.clone(), &submit.workspace.clone());
        if !self.sessions.contains_key(id) {
            return refuse(Code::NoSession, "the session ended. Nothing was merged");
        }
        let touches_game = |change: &Change| game.has(change.path());
        let touches_game = self
            .workspace(id, workspace)?
            .changes
            .iter()
            .any(touches_game);
        let merge = match self.merge_of(id, workspace, &submit.why, &submit.links)? {
            Ok(merge) => merge,
            Err(conflict) => return Ok(Next::Answer(Ok(conflict))),
        };
        if !touches_game {
            return Ok(Next::Merge(merge));
        }
        let revision = self.state.revision;
        self.playtests(&game.scripts)
            .map_err(|refusal| unknown(game, "Nothing was merged", refusal))?;
        let (_, scripts) = self
            .texts(id, &game.scripts, Some(workspace))
            .map_err(|refusal| unknown(game, "Nothing was merged", refusal))?;
        let (_, documents) = self.texts(id, &game.documents, Some(workspace))?;
        if self.state.revision != revision {
            // `texts` found a change by hand, so `merge` is old. The next look has both new.
            return self.find_next(submit, game);
        }
        if scripts.is_empty() {
            return Ok(Next::Merge(merge));
        }
        if Instant::now() > submit.until {
            // No playtest is to blame: those that ended all have a result.
            let seconds = PATIENCE.as_secs();
            self.log_stopped(submit, revision, Stopped::OutOfTime { seconds })?;
            return refuse(
                Code::BadRequest,
                "the playtests took too long. Nothing was merged. Submit again: what ran already \
                 doesn't run again",
            );
        }

        let content = content_of(&documents);
        if !submit.contents.contains(&content) {
            submit.contents.push(content);
            if submit.contents.len() > MAX_CONTENTS {
                return refuse(
                    Code::BadRequest,
                    "others changed the game again and again while your playtests ran. Nothing was \
                     merged. Submit again",
                );
            }
        }
        let (mut problems, mut is_done) = (Vec::new(), true);
        for (doc, text) in &scripts {
            let path = Path::parse(doc).map_err(|_| Refusal {
                code: Code::Internal,
                message: format!("{doc} isn't the name of a document"),
            })?;
            let script = data::read(doc, text)
                .and_then(|value| serde_json::from_value(value).map_err(|e| e.to_string()));
            let script: Script = match script {
                Ok(script) => script,
                Err(why) => {
                    let answer =
                        unplayable(revision, doc, vec![format!("isn't a playtest: {why}")]);
                    return Ok(Next::Answer(Ok(answer)));
                }
            };
            let hashed = check_script(&script).map_err(|refusal| about(doc, refusal))?;
            let key = Key {
                scene: game.scene.clone(),
                content,
                script: hashed,
                seed: script.seed().unwrap_or(Seed(0)),
            };
            if submit.running.contains(&key) {
                is_done = false;
                continue;
            }
            if let Some((_, misses)) = submit.done.iter().find(|(done, _)| *done == key) {
                problems.extend(misses.iter().map(|miss| miss.problem(&path)));
                continue;
            }
            let run = self.run_with(
                submit.call,
                id,
                Wanted {
                    key,
                    script,
                    document: Some(path.clone()),
                    revision,
                    workspace: Some(workspace.clone()),
                },
                &documents,
            );
            if let Some(result) = self.known_result(&run) {
                self.log_played(&run, &result.report, true)?;
                problems.extend(result.misses.iter().map(|miss| miss.problem(&path)));
                submit.done.push((run.key(), result.misses));
                continue;
            }
            is_done = false;
            if submit.running.len() < AT_ONCE {
                submit.running.push(run.key());
                return Ok(Next::Play(Box::new(run)));
            }
        }
        if !is_done {
            return Ok(Next::Wait);
        }
        if problems.is_empty() {
            return Ok(Next::Merge(merge));
        }
        problems.truncate(MAX_PROBLEMS);
        problems[0].message += ". If your change means to do that, change the playtest here, in the \
                                same workspace, and submit again";
        let outcome = Outcome::Invalid { problems };
        Ok(Next::Answer(Ok(Reply::Edited { outcome })))
    }

    /// Logs a submit that ended because its playtests gave no result in time. A playtest that had
    /// none is in the log already.
    fn log_stopped(
        &mut self,
        submit: &mut Submit,
        revision: Revision,
        why: Stopped,
    ) -> Result<(), Refusal> {
        // A session that closed meanwhile has nobody to name.
        let Some(live) = self.sessions.get(&submit.session) else {
            return Ok(());
        };
        let by = live.author();
        let stopped = Event::SubmitStopped {
            workspace: submit.workspace.clone(),
            revision,
            why,
        };
        self.commit(New::by(&submit.session, by, stopped))?;
        submit.stopped = true;
        Ok(())
    }

    /// Refuses an edit of the project itself that has to go through a workspace instead.
    pub(crate) fn check_direct(&self, edit: &Edit, game: &Playtests) -> Result<(), Refusal> {
        if !edit.changes.iter().any(|change| game.has(change.path())) {
            return Ok(());
        }
        let scripts = self
            .playtests(&game.scripts)
            .map_err(|refusal| unknown(game, "Nothing was changed", refusal))?;
        if scripts.iter().any(data::is_data) {
            return refuse(
                Code::NotAllowed,
                "this project has playtests, and an edit of the game must pass them. Fork a \
                 workspace, edit there and submit it. Nothing was changed",
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{io, sync::Arc, sync::mpsc::channel};

    use kepler_protocol::{
        AgentId, Pattern, Sequence, StateHash, VERSION,
        hub::{Call, Role},
        playtest::Report,
    };
    use serde_json::json;

    use super::*;
    use crate::{Config, Folder, Member, game::Seen, machine::Machine};

    struct Project(std::path::PathBuf);

    impl Drop for Project {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn call(hub: &mut Hub, session: Option<&SessionId>, request: serde_json::Value) -> Reply {
        let call = Call {
            id: 1,
            session: session.cloned(),
            request: serde_json::from_value(request).unwrap(),
        };
        match hub.call(call) {
            FromHub::Reply { result, .. } => result.unwrap(),
            other @ FromHub::Logged { .. } => panic!("{other:?}"),
        }
    }

    /// An audit must not blame a playtest that passed for a submit that only ran out of time.
    #[test]
    fn a_submit_out_of_time_names_no_playtest() {
        let name = format!("kepler-submit-{}", crate::private::secret().unwrap());
        let project = Project(std::env::temp_dir().join(name));
        std::fs::create_dir_all(project.0.join("playtests")).unwrap();
        let script = r#"{ "steps": [{ "advance": 1 }] }"#;
        std::fs::write(project.0.join("playtests/a.json"), script).unwrap();
        let config = Config {
            members: vec![Member {
                agent: AgentId("ada".into()),
                roles: vec![Role::Author],
                writes: vec![Pattern::parse("**").unwrap()],
            }],
            lease: 600,
        };
        let disk = Box::new(Folder::open(&project.0).unwrap());
        let mut hub = Hub::open(disk, Box::new(Machine), config).unwrap();
        let game = Playtests {
            documents: Pattern::parse("game/**").unwrap(),
            scripts: Pattern::parse("playtests/**").unwrap(),
            scene: "Arena".into(),
            program: Arc::new(|| Err(io::Error::other("nothing plays here"))),
            scenes: Arc::new(|_, _| vec![]),
            longest: PATIENCE,
        };
        let open = json!({ "type": "open", "version": VERSION, "agent": "ada", "role": "author",
                           "goal": "a goal" });
        let Reply::Opened { session } = call(&mut hub, None, open) else {
            panic!("no session")
        };
        let ada = session.id;
        let Reply::Forked { workspace, .. } = call(&mut hub, Some(&ada), json!({ "type": "fork" }))
        else {
            panic!("not forked")
        };
        let changes = json!([{ "do": "set", "path": "game/rules.json", "value": { "damage": 2 } }]);
        let edit = json!({ "base": 0, "reads": [], "changes": changes, "why": "harder" });
        let edit = json!({ "type": "edit", "edit": edit, "workspace": workspace });
        call(&mut hub, Some(&ada), edit);

        let (reply, answer) = channel();
        let submit = json!({ "type": "submit", "workspace": workspace, "why": "harder" });
        let call = Call {
            id: 2,
            session: Some(ada.clone()),
            request: serde_json::from_value(submit).unwrap(),
        };
        let mut submits = Submits::default();
        let id = submits.take(&mut hub, Job { call, reply }).unwrap();
        let mut runs = submits.go_on(&mut hub, id, &game).unwrap();
        let run = runs.pop().unwrap();
        let passed = Seen {
            report: Report {
                seed: Seed(0),
                ticks: 60,
                hash: StateHash(0),
                observations: Default::default(),
                failures: vec![],
                replay: None,
            },
            misses: vec![],
        };
        submits.ended(&mut hub, id, &run, &Ok(Played::Report(passed)), None);

        // The playtest passed, and then the submit's time is up.
        submits.all[0].until = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
        assert!(submits.go_on(&mut hub, id, &game).is_none());
        let Ok(FromHub::Reply {
            result: Err(refusal),
            ..
        }) = answer.try_recv()
        else {
            panic!("no refusal")
        };
        assert!(refusal.message.contains("took too long"), "{refusal:?}");
        let events: Vec<_> = hub
            .state
            .after(Sequence(0))
            .iter()
            .map(|line| line.entry.event.clone())
            .collect();
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Unfinished { .. })),
            "{events:?}"
        );
        let stopped = events.iter().find_map(|event| match event {
            Event::SubmitStopped { why, .. } => Some(why.clone()),
            _ => None,
        });
        assert_eq!(stopped, Some(Stopped::OutOfTime { seconds: 60 }));
        let refused = |hub: &Hub| {
            let lines = hub.state.after(Sequence(0)).iter();
            let refused = lines.filter_map(|line| match &line.entry.event {
                Event::Refused { request, code, .. } => Some((*request, *code)),
                _ => None,
            });
            refused.collect::<Vec<_>>()
        };
        // The stop is in the log, so its refusal isn't.
        assert_eq!(refused(&hub), []);

        // The next submit of the session is refused. That one isn't in the log yet.
        let (reply, _answer) = channel();
        let submit = json!({ "type": "submit", "workspace": "no-such-workspace", "why": "x" });
        let call = Call {
            id: 3,
            session: Some(ada),
            request: serde_json::from_value(submit).unwrap(),
        };
        assert!(submits.take(&mut hub, Job { call, reply }).is_none());
        assert_eq!(refused(&hub), [(Asked::Submit, Some(Code::NotFound))]);
    }

    #[test]
    fn a_failure_counts_also_if_no_path_leads_there() {
        let script = Path::parse("playtests/a.json").unwrap();
        let at = |at: String| {
            let message = "wrong".into();
            Miss { at, message }.problem(&script).path.to_string()
        };
        assert_eq!(
            at("/steps/1/tags/0".into()),
            "playtests/a.json#/steps/1/tags/0"
        );
        assert_eq!(at("/steps/~x".into()), "playtests/a.json");
    }
}
