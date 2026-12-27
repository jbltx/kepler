//! Who works on the project now, from the hub's log: role, goal, claims and tasks.
//!
//! The log names agents, never sessions, because a session's id is its key. So one agent with two
//! sessions is one row.

use std::collections::BTreeMap;

use kepler_protocol::{
    AgentId, ClaimId, Path, TaskId,
    hub::{Claim, Entry, Event, Role, TaskState},
};

/// One agent at work.
#[derive(Clone, Debug, PartialEq)]
pub struct Seat {
    pub role: Role,
    /// Written by the agent, so it is data.
    pub goal: String,
    /// Its sessions that are open.
    pub open: u32,
    pub claims: Vec<Claim>,
    /// The titles of the tasks that it took, written by whoever added them.
    pub tasks: Vec<(TaskId, String)>,
    /// What its last merged edit changed.
    pub changed: Vec<Path>,
}

#[derive(Default)]
pub struct Sessions {
    seats: BTreeMap<AgentId, Seat>,
    /// The title of every task, to name the ones that somebody takes.
    titles: BTreeMap<TaskId, String>,
}

impl Sessions {
    pub fn seats(&self) -> impl Iterator<Item = (&AgentId, &Seat)> {
        self.seats.iter()
    }

    pub fn hear(&mut self, entry: &Entry) {
        let by = entry.by.as_ref();
        match &entry.event {
            Event::Opened { goal } => {
                let Some(by) = by else { return };
                let seat = self.seats.entry(by.agent.clone()).or_insert_with(|| Seat {
                    role: by.role,
                    goal: String::new(),
                    open: 0,
                    claims: vec![],
                    tasks: vec![],
                    changed: vec![],
                });
                seat.role = by.role;
                seat.goal.clone_from(&goal.untrusted_text);
                seat.open += 1;
            }
            Event::Closed => {
                let Some(by) = by else { return };
                if let Some(seat) = self.seats.get_mut(&by.agent) {
                    seat.open = seat.open.saturating_sub(1);
                    if seat.open == 0 {
                        self.seats.remove(&by.agent);
                    }
                }
            }
            Event::Claimed { claim } => {
                if let Some(seat) = self.seats.get_mut(&claim.agent) {
                    seat.claims.push(claim.clone());
                }
            }
            Event::Released { claim } => self.release(claim),
            Event::TaskAdded { task } => {
                self.titles
                    .insert(task.id.clone(), task.title.untrusted_text.clone());
                if let TaskState::Taken(agent) = &task.state {
                    self.take(agent, &task.id);
                }
            }
            Event::TaskUpdated { task, state } => {
                for seat in self.seats.values_mut() {
                    seat.tasks.retain(|(id, _)| id != task);
                }
                if let TaskState::Taken(agent) = state {
                    self.take(agent, task);
                }
            }
            Event::Merged { paths, .. } => {
                let seat = by.and_then(|by| self.seats.get_mut(&by.agent));
                if let Some(seat) = seat {
                    seat.changed = paths.iter().map(|p| p.untrusted_path.clone()).collect();
                }
            }
            _ => {}
        }
    }

    fn release(&mut self, claim: &ClaimId) {
        for seat in self.seats.values_mut() {
            seat.claims.retain(|held| held.id != *claim);
        }
    }

    fn take(&mut self, agent: &AgentId, task: &TaskId) {
        let title = self.titles.get(task).cloned().unwrap_or_default();
        if let Some(seat) = self.seats.get_mut(agent) {
            seat.tasks.push((task.clone(), title));
        }
    }
}
