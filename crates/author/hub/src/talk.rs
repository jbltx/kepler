//! Messages, tasks and decisions.

use std::collections::BTreeSet;

use kepler_protocol::{
    AgentId, DecisionId, Pattern, SessionId, TaskId, Text, ThreadId,
    hub::{Author, Code, Event, Link, Recipient, Refusal, Reply, Role, Task, TaskState},
};
use serde::Serialize;

use crate::{
    DECISIONS, Hub, TASKS, check_text,
    files::{Decision, New},
    refuse,
    state::{FileVersion, untrusted},
    unsupported,
};

/// The most links in one message.
const MAX_LINKS: usize = 16;
/// A message to documents also reaches whoever changed them in the last day.
const RECENT: u64 = 24 * 60 * 60 * 1000;

fn note(folder: &str, id: &str, note: &impl Serialize) -> Result<Vec<FileVersion>, Refusal> {
    let text = serde_json::to_string_pretty(note).or_else(|e| {
        refuse(
            Code::Internal,
            format!("the hub can't write this down: {e}"),
        )
    })?;
    Ok(vec![FileVersion {
        doc: format!("{folder}/{id}.json"),
        text: Some(text + "\n"),
        write: true,
    }])
}

impl Hub {
    pub(crate) fn say(
        &mut self,
        id: &SessionId,
        to: Recipient,
        thread: Option<ThreadId>,
        text: &Text,
        links: Vec<Link>,
    ) -> Result<Reply, Refusal> {
        check_text(text)?;
        // The hub reads the document of each one.
        if links.len() > MAX_LINKS {
            let message = format!("a message has at most {MAX_LINKS} links. Send several");
            return refuse(Code::BadRequest, message);
        }
        if let Recipient::Agent(agent) = &to
            && self.member(agent).is_none()
        {
            return refuse(Code::NotFound, "this hub doesn't know that agent");
        }
        for link in &links {
            match link {
                Link::Value { path, revision } => {
                    self.follow_value(path, *revision)?;
                }
                Link::Replay { .. } | Link::Instance { .. } => return unsupported(),
            }
        }
        let thread = match thread {
            Some(thread) if !self.state.threads.contains_key(&thread) => {
                return refuse(Code::NotFound, "there is no such thread");
            }
            Some(thread) => thread,
            None => ThreadId(self.new_id()?),
        };
        let readers = match &to {
            Recipient::Documents(pattern) => self.at_work_on(pattern),
            _ => vec![],
        };
        let said = Event::Said {
            thread: thread.clone(),
            to,
            message: untrusted(text),
            links,
        };
        self.commit(New {
            readers,
            ..New::by(id, self.sessions[id].author(), said)
        })?;
        Ok(Reply::Said { thread })
    }

    /// Whoever claims or recently changed these documents.
    fn at_work_on(&mut self, documents: &Pattern) -> Vec<AgentId> {
        let since = self.host.now().saturating_sub(RECENT);
        let claims = self.state.claims.iter();
        let claims = claims.filter(|held| held.claim.what.iter().any(|w| w.overlaps(documents)));
        let mut agents: BTreeSet<_> = claims.map(|held| held.claim.agent.clone()).collect();
        for line in &self.state.log {
            if let (Event::Merged { paths, .. }, Some(by)) = (&line.entry.event, &line.entry.by)
                && line.entry.time >= since
                && paths.iter().any(|path| documents.matches(&path.untrusted_path))
                // Whoever edits without the hub has no inbox.
                && self.member(&by.agent).is_some()
            {
                agents.insert(by.agent.clone());
            }
        }
        agents.into_iter().collect()
    }

    pub(crate) fn add_task(
        &mut self,
        id: &SessionId,
        by: Author,
        title: &Text,
        done_when: &Text,
    ) -> Result<Reply, Refusal> {
        check_text(title)?;
        check_text(done_when)?;
        let task = Task {
            id: TaskId(self.new_id()?),
            by: by.agent.clone(),
            title: untrusted(title),
            done_when: untrusted(done_when),
            state: TaskState::Open,
        };
        let reply = Reply::TaskAdded {
            task: task.id.clone(),
        };
        self.commit(New {
            files: note(TASKS, &task.id.0, &task)?,
            ..New::by(id, by, Event::TaskAdded { task })
        })?;
        Ok(reply)
    }

    pub(crate) fn update_task(
        &mut self,
        id: &SessionId,
        by: Author,
        task: &TaskId,
        state: TaskState,
    ) -> Result<Reply, Refusal> {
        self.sync_notes()?;
        let Some(known) = self.state.tasks.iter().find(|known| known.id == *task) else {
            return refuse(Code::NotFound, "there is no such task");
        };
        let is_other = |agent: &AgentId| *agent != by.agent && by.role != Role::Coordinator;
        if let TaskState::Taken(agent) = &state {
            if self.member(agent).is_none() {
                return refuse(Code::NotFound, "this hub doesn't know that agent");
            }
            if is_other(agent) {
                return refuse(Code::NotAllowed, "only a coordinator gives tasks to others");
            }
        }
        // If the agent that took it is gone, anybody can go on.
        if let TaskState::Taken(agent) = &known.state
            && is_other(agent)
            && self.sessions.values().any(|l| l.session.agent == *agent)
        {
            return refuse(
                Code::NotAllowed,
                "another agent works on this task. Ask it or a coordinator",
            );
        }
        let changed = Task {
            state: state.clone(),
            ..known.clone()
        };
        let updated = Event::TaskUpdated {
            task: task.clone(),
            state,
        };
        self.commit(New {
            files: note(TASKS, &task.0, &changed)?,
            ..New::by(id, by, updated)
        })?;
        Ok(Reply::Done)
    }

    pub(crate) fn decide(
        &mut self,
        id: &SessionId,
        by: Author,
        title: &Text,
        why: &Text,
    ) -> Result<Reply, Refusal> {
        check_text(title)?;
        check_text(why)?;
        let decision = Decision {
            id: self.new_id()?,
            time: self.host.now(),
            by: by.clone(),
            title: untrusted(title),
            why: untrusted(why),
        };
        let key = DecisionId(decision.id.clone());
        let decided = Event::Decided {
            decision: key.clone(),
            title: decision.title.clone(),
            why: decision.why.clone(),
        };
        self.commit(New {
            files: note(DECISIONS, &decision.id, &decision)?,
            decided: Some(decision.time),
            ..New::by(id, by, decided)
        })?;
        Ok(Reply::Decided { decision: key })
    }
}
