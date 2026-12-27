//! Whose call the hub works on next.
//!
//! The hub has one thread for all calls. A connection takes a turn before it parses a call, and keeps
//! it until that thread is done with the call. So only one call is parsed at a time: a large one can
//! take a lot of memory. And callers take turns instead of first come, first served: an agent with
//! many connections gets as many turns as one with a single connection.

use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Condvar, Mutex, MutexGuard, PoisonError},
};

use kepler_protocol::AgentId;

/// Who waits for a turn. `None` stands for the programs of the user.
pub(crate) type Caller = Option<AgentId>;

#[derive(Default)]
pub(crate) struct Turns {
    line: Mutex<Line>,
    changed: Condvar,
}

/// The turn of one call. The next one starts when it is dropped.
pub(crate) struct Turn<'a>(&'a Turns);

impl Turns {
    fn line(&self) -> MutexGuard<'_, Line> {
        self.line.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Waits for the caller's turn.
    pub fn take(&self, caller: Caller) -> Turn<'_> {
        let mut line = self.line();
        let ticket = line.join(caller);
        line.go_on();
        let is_other = |line: &mut Line| line.now != Some(ticket);
        drop(self.changed.wait_while(line, is_other));
        Turn(self)
    }

    /// Whether somebody waits for a turn.
    #[cfg(test)]
    pub fn has_waiting(&self) -> bool {
        !self.line().waiting.is_empty()
    }
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        let mut line = self.0.line();
        line.now = None;
        line.go_on();
        self.0.changed.notify_all();
    }
}

#[derive(Default)]
struct Line {
    next: u64,
    /// The tickets of each caller, oldest first.
    waiting: BTreeMap<Caller, VecDeque<u64>>,
    /// The callers that wait, in the order of their next turn.
    ring: VecDeque<Caller>,
    /// The ticket whose turn it is.
    now: Option<u64>,
}

impl Line {
    fn join(&mut self, caller: Caller) -> u64 {
        let ticket = self.next;
        self.next += 1;
        let tickets = self.waiting.entry(caller.clone()).or_default();
        if tickets.is_empty() {
            self.ring.push_back(caller);
        }
        tickets.push_back(ticket);
        ticket
    }

    /// Gives the next caller its turn, unless one runs.
    fn go_on(&mut self) {
        if self.now.is_some() {
            return;
        }
        let Some(caller) = self.ring.pop_front() else {
            return;
        };
        let Some(tickets) = self.waiting.get_mut(&caller) else {
            return;
        };
        self.now = tickets.pop_front();
        if tickets.is_empty() {
            self.waiting.remove(&caller);
        } else {
            self.ring.push_back(caller);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn caller(name: &str) -> Caller {
        Some(AgentId(name.into()))
    }

    #[test]
    fn callers_take_turns_and_one_runs_at_a_time() {
        let mut line = Line::default();
        let first = line.join(None);
        line.go_on();
        assert_eq!(line.now, Some(first));
        // Ada has three connections, Bob one. They come while the user's call runs.
        let ada: Vec<_> = (0..3).map(|_| line.join(caller("ada"))).collect();
        let bob = line.join(caller("bob"));
        line.go_on();
        assert_eq!(line.now, Some(first), "only one runs");
        let mut order = vec![];
        for _ in 0..4 {
            line.now = None;
            line.go_on();
            order.extend(line.now);
        }
        assert_eq!(order, [ada[0], bob, ada[1], ada[2]]);
        line.now = None;
        line.go_on();
        assert_eq!(line.now, None);
        assert!(line.waiting.is_empty() && line.ring.is_empty());
    }

    #[test]
    fn a_caller_that_comes_back_waits_in_line() {
        let mut line = Line::default();
        let ada = line.join(caller("ada"));
        line.go_on();
        let bob = line.join(caller("bob"));
        let again = line.join(caller("ada"));
        let carl = line.join(caller("carl"));
        assert_eq!(line.now, Some(ada));
        let mut order = vec![];
        for _ in 0..3 {
            line.now = None;
            line.go_on();
            order.extend(line.now);
        }
        assert_eq!(order, [bob, again, carl]);
    }
}
