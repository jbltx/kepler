//! Links: what led to a change, and the evidence in a message.

use kepler_protocol::{
    ContentHash, Sequence,
    hub::{Code, Event, Link, Read, Refusal, Reply},
};

use crate::{
    Hub,
    inbox::{MAX_ENTRIES, page},
    refuse,
    state::{Line, Record},
    unsupported,
};

/// The most links in one message or change.
const MAX_LINKS: usize = 16;

/// Whether an entry is about the thread, the decision or the task of a link, or links to it too.
fn is_about(event: &Event, link: &Link) -> bool {
    match (event, link) {
        (Event::Said { thread, .. }, Link::Thread { thread: wanted }) if thread == wanted => true,
        (Event::Said { links, .. } | Event::Merged { links, .. }, _) => links.contains(link),
        (
            Event::Decided { decision, .. } | Event::Withdrawn { decision, .. },
            Link::Decision { decision: wanted },
        ) => decision == wanted,
        (Event::TaskAdded { task }, Link::Task { task: wanted }) => task.id == *wanted,
        (Event::TaskUpdated { task, .. }, Link::Task { task: wanted }) => task == wanted,
        _ => false,
    }
}

impl Hub {
    /// Each link must lead somewhere, so that whoever follows it later finds something.
    pub(crate) fn check_links(&mut self, links: &[Link]) -> Result<(), Refusal> {
        // The hub reads the document of each one.
        if links.len() > MAX_LINKS {
            let message = format!("there are at most {MAX_LINKS} links at once. Keep the best");
            return refuse(Code::BadRequest, message);
        }
        links.iter().try_for_each(|link| self.check_link(link))
    }

    fn check_link(&mut self, link: &Link) -> Result<(), Refusal> {
        let state = &self.state;
        let (known, what) = match link {
            Link::Value { path, revision } => {
                return self.follow_value(path, *revision).map(|_| ());
            }
            Link::Replay { .. } | Link::Instance { .. } => return unsupported(),
            Link::Thread { thread } => (state.threads.contains_key(thread), "thread"),
            Link::Decision { decision } => {
                // Its file can be gone by now. What it led to is still in the log.
                let is_it = |line: &Line| match &line.entry.event {
                    Event::Decided { decision: made, .. } => made == decision,
                    _ => false,
                };
                (state.log.iter().any(is_it), "decision")
            }
            Link::Task { task } => (state.tasks.iter().any(|known| known.id == *task), "task"),
            Link::Script { script } => return self.script(script).map(|_| ()),
        };
        if known {
            return Ok(());
        }
        refuse(Code::NotFound, format!("there is no such {what}"))
    }

    fn script(&self, script: &ContentHash) -> Result<Reply, Refusal> {
        let kept = self.state.scripts.get(script);
        match kept.map(|place| self.line(*place)).transpose()? {
            Some(Record {
                script: Some(script),
                ..
            }) => Ok(Reply::Script { script }),
            _ => refuse(
                Code::NotFound,
                "the log has no such script. If the playtest names a document, read that at its \
                 revision",
            ),
        }
    }

    pub(crate) fn follow(&mut self, link: &Link, after: Sequence) -> Result<Reply, Refusal> {
        match link {
            Link::Value { path, revision } => {
                let value = self.follow_value(path, *revision)?;
                Ok(Reply::Values {
                    revision: *revision,
                    values: vec![Read {
                        path: path.clone(),
                        value: Some(value),
                    }],
                })
            }
            Link::Script { script } => self.script(script),
            _ => {
                self.check_link(link)?;
                self.check_cursor(after)?;
                let lines = self.state.after(after).iter();
                let about = lines.filter(|line| is_about(&line.entry.event, link));
                let (entries, more) = page(about, MAX_ENTRIES);
                let next = match entries.last() {
                    Some(last) if more => last.sequence,
                    _ => self.state.end(),
                };
                Ok(Reply::Entries { entries, next })
            }
        }
    }
}
