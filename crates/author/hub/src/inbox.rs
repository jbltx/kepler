//! What a session hears about the others.

use std::num::NonZeroU32;

use kepler_protocol::{
    Path, Pattern, Sequence, SessionId,
    hub::{Brief, Claim, Code, Entry, Event, Recipient, Refusal, Reply, TaskState},
};

use crate::{
    Hub, Live, refuse,
    state::{Line, State},
};

/// The most entries in an inbox. The next one has the rest.
const MAX_INBOX: usize = 20;
/// The most entries in a reply. Its cursor leads to the rest.
const MAX_ENTRIES: usize = 200;

impl State {
    /// Whether a line touches what a session claims or read, its threads or its tasks.
    fn concerns(&self, live: &Live, line: &Line) -> bool {
        let me = &live.session;
        let claims = || {
            let mine = self.claims.iter();
            mine.filter(|held| held.from.as_ref() == Some(&me.id))
        };
        let at_work = |what: &[Pattern]| {
            what.iter().any(|w| {
                live.reads.iter().any(|path| w.matches(path))
                    || claims().any(|held| held.claim.what.iter().any(|mine| mine.overlaps(w)))
            })
        };
        let changed = |path: &Path| {
            live.reads.iter().any(|read| read.overlaps(path))
                || claims().any(|held| held.claim.what.iter().any(|mine| mine.matches(path)))
        };
        match &line.entry.event {
            Event::Merged { paths, .. } => paths.iter().any(changed),
            Event::Claimed { claim } => at_work(&claim.what),
            Event::Released { claim } => {
                let claim = self.log.iter().find_map(|line| match &line.entry.event {
                    Event::Claimed { claim: c } if c.id == *claim => Some(c),
                    _ => None,
                });
                claim.is_some_and(|claim: &Claim| at_work(&claim.what))
            }
            Event::Said { thread, to, .. } => {
                let thread = self.threads.get(thread);
                let mine = thread
                    .is_some_and(|t| t.agents.contains(&me.agent) || t.roles.contains(&me.role));
                mine || matches!(to, Recipient::Role(role) if *role == me.role)
            }
            Event::TaskUpdated { state, .. } => *state == TaskState::Taken(me.agent.clone()),
            _ => false,
        }
    }
}

impl Hub {
    /// Whether a session did this itself, or an earlier session of its agent.
    fn is_own(&self, live: &Live, line: &Line) -> bool {
        let same_agent = line.entry.by.as_ref().map(|by| &by.agent) == Some(&live.session.agent);
        // Another open session of the same agent is somebody else.
        let other = line.from.as_ref().filter(|from| **from != live.session.id);
        same_agent && !other.is_some_and(|from| self.sessions.contains_key(from))
    }

    /// The first entries for a session after a place in the log, and whether there are more.
    fn relevant(
        &self,
        live: &Live,
        after: Sequence,
        until: Sequence,
        most: usize,
    ) -> (Vec<Entry>, bool) {
        let lines = self.state.after(after).iter();
        let lines = lines.take_while(|line| line.entry.sequence <= until);
        let mut found = lines
            .filter(|line| !self.is_own(live, line) && self.state.concerns(live, line))
            .map(|line| line.entry.clone());
        let entries = found.by_ref().take(most).collect();
        (entries, found.next().is_some())
    }

    pub(crate) fn take_inbox(&mut self, id: &SessionId, until: Sequence) -> Vec<Entry> {
        let live = &self.sessions[id];
        let (entries, more) = self.relevant(live, live.told, until, MAX_INBOX);
        let told = match entries.last() {
            Some(last) if more => last.sequence,
            _ => live.told.max(until),
        };
        self.tell(id, told);
        entries
    }

    fn tell(&mut self, id: &SessionId, told: Sequence) {
        if let Some(live) = self.sessions.get_mut(id) {
            live.told = told;
        }
    }

    /// The agent has the replies up to now. Before this, a crash could still lose the last one.
    pub(crate) fn has_heard(&mut self, id: &SessionId) {
        if let Some(live) = self.sessions.get(id) {
            let agent = live.session.agent.clone();
            // Another session of this agent may have heard more.
            let told = self.state.told.entry(agent).or_default();
            *told = live.told.max(*told);
        }
    }

    fn check_cursor(&self, after: Sequence) -> Result<(), Refusal> {
        if after > self.state.end() {
            return refuse(Code::BadRequest, "the cursor is ahead of the hub's log");
        }
        Ok(())
    }

    pub(crate) fn wait(&mut self, id: &SessionId, after: Sequence) -> Result<Reply, Refusal> {
        self.check_cursor(after)?;
        let end = self.state.end();
        let live = &self.sessions[id];
        let (entries, more) = self.relevant(live, after, end, MAX_ENTRIES);
        let next = match entries.last() {
            Some(last) if more => last.sequence,
            _ => end,
        };
        // Only if the inbox had everything before `after`.
        if live.told >= after {
            self.tell(id, live.told.max(next));
        }
        Ok(Reply::Entries { entries, next })
    }

    pub(crate) fn log(&self, after: Sequence, limit: NonZeroU32) -> Result<Reply, Refusal> {
        self.check_cursor(after)?;
        let limit = usize::try_from(limit.get()).unwrap_or(MAX_ENTRIES);
        let lines = self.state.after(after).iter();
        let entries: Vec<_> = lines
            .take(limit.min(MAX_ENTRIES))
            .map(|line| line.entry.clone())
            .collect();
        let next = entries.last().map_or(after, |last| last.sequence);
        Ok(Reply::Entries { entries, next })
    }

    pub(crate) fn brief(&mut self, id: &SessionId) -> Result<Reply, Refusal> {
        self.sync_notes()?;
        let known: Vec<_> = self.state.known().cloned().collect();
        let known: Vec<_> = known
            .into_iter()
            .filter(|doc| !crate::state::is_private(doc))
            .collect();
        // A document that somebody is repairing must not keep others from their brief.
        self.sync(&known, true)?;

        let live = &self.sessions[id];
        let lines = self.state.after(live.news);
        let mut news = lines
            .iter()
            .filter(|line| line.from.as_ref() != Some(id))
            .map(|line| line.entry.clone());
        let first: Vec<_> = news.by_ref().take(MAX_ENTRIES).collect();
        let cursor = match first.last() {
            Some(last) if news.next().is_some() => last.sequence,
            _ => self.state.end(),
        };
        let mut decisions: Vec<_> = self.state.decisions.values().collect();
        decisions.sort();
        let entry = |sequence: &Sequence| {
            let line = self.state.after(Sequence(sequence.0 - 1)).first();
            line.map(|line| line.entry.clone())
        };
        let is_open = |state: &TaskState| !matches!(state, TaskState::Done | TaskState::Dropped);
        let tasks = self.state.tasks.iter().filter(|task| is_open(&task.state));
        let brief = Brief {
            goal: live.session.goal.clone(),
            revision: self.state.revision,
            tasks: tasks.cloned().collect(),
            claims: self.state.claims.iter().map(|h| h.claim.clone()).collect(),
            decisions: decisions.into_iter().filter_map(entry).collect(),
            news: first,
            cursor,
        };
        if let Some(live) = self.sessions.get_mut(id) {
            live.briefed = true;
            live.news = cursor;
        }
        Ok(Reply::Brief { brief })
    }
}
