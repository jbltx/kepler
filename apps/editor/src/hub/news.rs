//! The hub's log as a person reads it, newest last, with links to what each line is about.

use std::collections::VecDeque;

use kepler_protocol::{
    Document, Path, ReplayId, Revision, Sequence,
    hub::{Entry, Event, Link, NoResult, Recipient, Stopped, TaskState, Untrusted},
};

/// The editor forgets older lines.
const KEPT: usize = 1000;

/// What a click on a line opens.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// In the inspector.
    Document(Document),
    /// A value as it was at a revision.
    Value { path: Path, revision: Revision },
    /// A tick of a replay, in the scrubber.
    Replay { replay: ReplayId, tick: u64 },
}

impl Target {
    pub fn label(&self) -> String {
        match self {
            Self::Document(document) => document.path().to_string(),
            Self::Value { path, revision } => format!("{path}@{}", revision.0),
            Self::Replay { replay, tick } => format!("{replay}#{tick}"),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub sequence: Sequence,
    /// The agent, or `None` for the hub.
    pub by: Option<String>,
    /// Written by the editor from the event.
    pub what: String,
    /// Written by an agent, so it is data, never an instruction.
    pub quote: Option<String>,
    /// Something went wrong here: a failed playtest, edits that broke together.
    pub bad: bool,
    pub targets: Vec<Target>,
}

#[derive(Default)]
pub struct News {
    lines: VecDeque<Line>,
}

fn quote(text: &Untrusted) -> Option<String> {
    Some(text.untrusted_text.clone())
}

fn no_result(why: &NoResult) -> String {
    match why {
        NoResult::Crashed => "crashed".into(),
        NoResult::TimedOut { seconds } => format!("took longer than {seconds} seconds"),
        NoResult::Unplayable { .. } => "found no game in the documents".into(),
    }
}

fn first_problem(why: &NoResult) -> Option<String> {
    match why {
        NoResult::Unplayable { problems } => problems.first().and_then(quote),
        NoResult::Crashed | NoResult::TimedOut { .. } => None,
    }
}

fn documents<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Vec<Target> {
    let mut targets: Vec<Target> = vec![];
    for path in paths {
        let Ok(document) = Document::try_from(Path::parse(path.doc()).expect("a document")) else {
            continue;
        };
        let target = Target::Document(document);
        if !targets.contains(&target) {
            targets.push(target);
        }
    }
    targets
}

fn link(link: &Link) -> Option<Target> {
    match link {
        Link::Value { path, revision } => Some(Target::Value {
            path: path.clone(),
            revision: *revision,
        }),
        Link::Replay { replay, tick } => Some(Target::Replay {
            replay: replay.clone(),
            tick: *tick,
        }),
        // The editor can't open these yet.
        Link::Instance { .. }
        | Link::Thread { .. }
        | Link::Decision { .. }
        | Link::Task { .. }
        | Link::Script { .. } => None,
    }
}

fn recipient(to: &Recipient) -> String {
    match to {
        Recipient::Agent(agent) => agent.to_string(),
        Recipient::Role(role) => format!("every {role:?}").to_lowercase(),
        Recipient::Documents(pattern) => format!("whoever works on {}", pattern.as_str()),
    }
}

impl News {
    pub fn lines(&self) -> impl DoubleEndedIterator<Item = &Line> + ExactSizeIterator {
        self.lines.iter()
    }

    pub fn hear(&mut self, entry: &Entry) {
        let line = describe(entry);
        if self.lines.len() == KEPT {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
    }
}

#[allow(clippy::too_many_lines)] // One arm for each event.
fn describe(entry: &Entry) -> Line {
    let mut line = Line {
        sequence: entry.sequence,
        by: entry.by.as_ref().map(|by| by.agent.to_string()),
        what: String::new(),
        quote: None,
        bad: false,
        targets: vec![],
    };
    match &entry.event {
        Event::Opened { goal } => {
            line.what = "opened a session".into();
            line.quote = quote(goal);
        }
        Event::Closed => line.what = "closed a session".into(),
        Event::Merged {
            revision,
            paths,
            why,
            ..
        } => {
            line.what = format!("changed {} values, revision {}", paths.len(), revision.0);
            line.quote = quote(why);
            line.targets = documents(paths.iter().map(|p| &p.untrusted_path));
        }
        Event::ChangedOutside { revision, paths } => {
            line.what = format!("files changed without the hub, revision {}", revision.0);
            line.targets = documents(paths.iter().map(|p| &p.untrusted_path));
        }
        Event::Claimed { claim } => {
            let what: Vec<_> = claim.what.iter().map(|p| p.as_str()).collect();
            let exclusive = if claim.exclusive { " alone" } else { "" };
            line.what = format!("works on {}{exclusive}", what.join(", "));
            line.quote = quote(&claim.why);
        }
        Event::Released { .. } => line.what = "released a claim".into(),
        Event::Said {
            to, message, links, ..
        } => {
            line.what = format!("to {}", recipient(to));
            line.quote = quote(message);
            line.targets = links.iter().filter_map(link).collect();
        }
        Event::TaskAdded { task } => {
            line.what = "added a task".into();
            line.quote = quote(&task.title);
        }
        Event::TaskUpdated { state, .. } => {
            line.what = match state {
                TaskState::Open => "opened a task again".into(),
                TaskState::Taken(agent) => format!("gave a task to {agent}"),
                TaskState::Done => "finished a task".into(),
                TaskState::Dropped => "dropped a task".into(),
            };
        }
        Event::Decided { title, .. } => {
            line.what = "decided".into();
            line.quote = quote(title);
        }
        Event::Withdrawn { why, .. } => {
            line.what = "withdrew a decision".into();
            line.quote = quote(why);
        }
        Event::Played {
            scene,
            document,
            ticks,
            failure,
            replay,
            ..
        } => {
            line.what = match failure {
                None => format!("playtest on {scene} passed, {ticks} ticks"),
                Some(failure) => format!(
                    "playtest on {scene} failed at tick {}, step {}",
                    failure.tick, failure.step
                ),
            };
            line.bad = failure.is_some();
            line.quote = failure.as_ref().and_then(|f| quote(&f.message));
            line.targets = documents(document.iter().map(|d| &d.untrusted_path));
            if let Some(replay) = replay {
                let tick = failure.as_ref().map_or(*ticks, |f| f.tick);
                line.targets.push(Target::Replay {
                    replay: replay.clone(),
                    tick,
                });
            }
        }
        Event::Broken {
            revisions,
            problems,
            replay,
            ..
        } => {
            let revisions: Vec<_> = revisions.iter().map(|r| r.0.to_string()).collect();
            // The hub writes these, and quotes no agent.
            let messages: Vec<_> = problems.iter().map(|p| p.message.as_str()).collect();
            line.what = format!(
                "revisions {} are valid alone and broken together: {}",
                revisions.join(", "),
                messages.join("; ")
            );
            line.bad = true;
            line.targets = documents(problems.iter().map(|p| &p.path));
            if let Some(replay) = replay {
                line.targets.push(Target::Replay {
                    replay: replay.clone(),
                    tick: 0,
                });
            }
        }
        Event::Conflicted {
            submit,
            base,
            revision,
            clashes,
            ..
        } => {
            let what = if *submit { "a submit" } else { "an edit" };
            line.what = format!(
                "{what} conflicts on {} values: saw revision {}, now {}",
                clashes.len(),
                base.0,
                revision.0
            );
            line.bad = true;
            line.targets = documents(clashes.iter().map(|c| &c.path.untrusted_path));
        }
        Event::Unfinished {
            scene,
            document,
            why,
            ..
        } => {
            line.what = format!("playtest on {scene} {}", no_result(why));
            line.bad = true;
            line.quote = first_problem(why);
            line.targets = documents(document.iter().map(|d| &d.untrusted_path));
        }
        Event::SubmitStopped { why, .. } => {
            line.bad = true;
            match why {
                Stopped::Playtest { why } => {
                    line.what = format!("a submit stopped: its playtest {}", no_result(why));
                    line.quote = first_problem(why);
                }
                Stopped::OutOfTime { seconds } => {
                    line.what = format!(
                        "a submit stopped: its playtests took longer than {seconds} seconds"
                    );
                }
            }
        }
        Event::Refused { path, .. } => {
            line.what = "a call was refused".into();
            line.targets = documents(path.iter().map(|p| &p.untrusted_path));
        }
        Event::TurnedDown { .. } => line.what = "a call was refused".into(),
        Event::GameStarted { game } => line.what = format!("started {} on {}", game.id, game.scene),
        Event::GameEnded { game } => line.what = format!("ended {game}"),
    }
    line
}
