//! What a session hears about the others.

use std::num::NonZeroU32;

use kepler_protocol::{
    Path, Pattern, Sequence, SessionId,
    hub::{Brief, Code, Entry, Event, Recipient, Refusal, Reply, TaskState},
};

use crate::{
    Hub, Live, data, refuse,
    state::{Line, State},
};

/// The most entries in an inbox. The next one has the rest.
const MAX_INBOX: usize = 20;
/// The most entries in a reply. Its cursor leads to the rest.
pub(crate) const MAX_ENTRIES: usize = 200;

/// The first entries of some lines, and whether there are more. At least one, however large it is.
pub(crate) fn page<'a>(lines: impl Iterator<Item = &'a Line>, most: usize) -> (Vec<Entry>, bool) {
    let (mut entries, mut room) = (Vec::new(), data::MAX_BYTES);
    for line in lines {
        let fits = data::fits(&line.entry, &mut room);
        if entries.len() == most || !(fits || entries.is_empty()) {
            return (entries, true);
        }
        entries.push(line.entry.clone());
    }
    (entries, false)
}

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
                live.reads.matches(w)
                    || claims().any(|held| held.claim.what.iter().any(|mine| mine.overlaps(w)))
            })
        };
        let changed = |path: &Path| {
            live.reads.overlaps(path)
                || claims().any(|held| held.claim.what.iter().any(|mine| mine.matches(path)))
        };
        match &line.entry.event {
            Event::Merged { paths, .. } | Event::ChangedOutside { paths, .. } => {
                paths.iter().any(|path| changed(&path.untrusted_path))
            }
            Event::Claimed { claim } => at_work(&claim.what),
            Event::Released { claim } => self.claimed(claim).is_some_and(at_work),
            Event::Said { thread, to, .. } => {
                let thread = self.threads.get(thread);
                let mine = thread
                    .is_some_and(|t| t.agents.contains(&me.agent) || t.roles.contains(&me.role));
                mine || matches!(to, Recipient::Role(role) if *role == me.role)
            }
            Event::TaskUpdated { task, state } => {
                *state == TaskState::Taken(me.agent.clone())
                    || crate::asked::hears(&self.tasks, task, &me.agent)
            }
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
        let found =
            lines.filter(|line| !self.is_own(live, line) && self.state.concerns(live, line));
        page(found, most)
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

    pub(crate) fn check_cursor(&self, after: Sequence) -> Result<(), Refusal> {
        if after > self.state.end() {
            return refuse(Code::BadRequest, "the cursor is ahead of the hub's log");
        }
        Ok(())
    }

    /// Whether a wait after this place would end now. It also does if its session is gone.
    ///
    /// Unlike a call, this changes nothing: it doesn't renew the lease of a client that is gone.
    pub(crate) fn has_news(&self, session: Option<&SessionId>, after: Sequence) -> bool {
        let live = session.and_then(|id| self.sessions.get(id));
        live.is_none_or(|live| {
            let (entries, _) = self.relevant(live, after, self.state.end(), 1);
            !entries.is_empty()
        })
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
        let (entries, _) = page(lines, limit.min(MAX_ENTRIES));
        let next = entries.last().map_or(after, |last| last.sequence);
        Ok(Reply::Entries { entries, next })
    }

    pub(crate) fn brief(&mut self, id: &SessionId) -> Result<Reply, Refusal> {
        self.sync_notes()?;
        self.settle_asked()?;
        let known: Vec<_> = self.state.known().cloned().collect();
        let known: Vec<_> = known
            .into_iter()
            .filter(|doc| !crate::state::is_private(doc))
            .collect();
        // A document that somebody is repairing must not keep others from their brief.
        self.sync(&known, true)?;

        let live = &self.sessions[id];
        let lines = self.state.after(live.news);
        let lines = lines.iter().filter(|line| line.from.as_ref() != Some(id));
        let (news, more) = page(lines, MAX_ENTRIES);
        let cursor = match news.last() {
            Some(last) if more => last.sequence,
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
            news,
            cursor,
        };
        if let Some(live) = self.sessions.get_mut(id) {
            live.briefed = true;
            live.news = cursor;
        }
        Ok(Reply::Brief { brief })
    }
}
