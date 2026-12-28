//! `kepler retro`: what went wrong, counted from the log.

use std::collections::{BTreeMap, BTreeSet};

use kepler_hub::{Past, WorkspaceChange};
use kepler_protocol::{
    AgentId, Sequence, WorkspaceId,
    hub::{Entry, Event, Recipient, Refusal, UntrustedPath},
};
use serde::{Deserialize, Serialize};

use crate::{Changes, made};

/// Counts of what slowed the agents down. Each list is oldest first.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Retro {
    /// All entries of the log.
    pub entries: u64,
    /// Edits that made a revision, by agents and from outside the hub.
    pub edits: u64,
    /// Edits and submits that ran into a change they hadn't seen.
    pub conflicts: Vec<Entry>,
    /// Calls that were turned down: the conflicts, submits that stopped, and every other refusal.
    /// Logs of older hubs only have the first two.
    pub refused: Vec<Entry>,
    /// How many of [`Retro::refused`] there are of each kind: the request, then why, such as
    /// `edit: notAllowed`, `submit: conflict` or `submit: invalid`.
    pub refused_by_kind: BTreeMap<String, u64>,
    /// Changes that a later edit set back to what they were.
    pub taken_back: Vec<TakenBack>,
    /// Workspaces thrown away, with their edits.
    pub discarded: Vec<Discarded>,
    /// Playtests that failed, or gave no result.
    pub failed_playtests: Vec<Entry>,
    pub waiting: Waiting,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakenBack {
    pub edit: Sequence,
    pub path: UntrustedPath,
    pub by: Sequence,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Discarded {
    pub workspace: WorkspaceId,
    pub agent: Option<AgentId>,
    pub edits: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Waiting {
    /// From a message to an agent until that agent's next message in the thread.
    pub for_answers: Wait,
    /// Messages to an agent that it never answered in their thread.
    pub unanswered: Vec<Sequence>,
    /// From a conflict until its author's next merge.
    pub after_conflicts: Wait,
    /// Conflicts whose author merged nothing after them.
    pub never_merged: Vec<Sequence>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Wait {
    pub count: u64,
    /// Milliseconds.
    pub total: u64,
    pub longest: u64,
}

impl Wait {
    fn add(&mut self, from: u64, to: u64) {
        let took = to.saturating_sub(from);
        self.count += 1;
        self.total += took;
        self.longest = self.longest.max(took);
    }
}

/// # Errors
/// What [`Past::value`] says.
pub fn retro(past: &Past) -> Result<Retro, Refusal> {
    let all: Vec<&Entry> = past.entries().collect();
    let pick = |wanted: &dyn Fn(&Event) -> bool| -> Vec<Entry> {
        let found = all.iter().filter(|e| wanted(&e.event));
        found.map(|e| (*e).clone()).collect()
    };
    let conflicts = pick(&|event| matches!(event, Event::Conflicted { .. }));
    let refused = pick(&|event| refusal_kind(event).is_some());
    let mut refused_by_kind = BTreeMap::new();
    for kind in refused.iter().filter_map(|e| refusal_kind(&e.event)) {
        *refused_by_kind.entry(kind).or_default() += 1;
    }
    let failed_playtests = pick(&|event| match event {
        Event::Played { failure, .. } => failure.is_some(),
        Event::Unfinished { .. } => true,
        _ => false,
    });

    let mut changes = Changes::default();
    let mut taken_back = Vec::new();
    let mut seen = BTreeSet::new();
    for entry in &all {
        let Some((_, paths)) = made(entry) else {
            continue;
        };
        for path in paths {
            let of = changes.of(past, &path.untrusted_path)?;
            for pair in of.windows(2) {
                let (change, next) = (&pair[0], &pair[1]);
                let key = (change.entry.sequence, next.entry.sequence);
                if change.entry.sequence == entry.sequence
                    && change.undone_by(next)
                    && seen.insert(key)
                {
                    taken_back.push(TakenBack {
                        edit: key.0,
                        path: path.clone(),
                        by: key.1,
                    });
                }
            }
        }
    }

    let mut workspaces: BTreeMap<&WorkspaceId, (Option<AgentId>, u64)> = BTreeMap::new();
    let mut discarded = Vec::new();
    for step in past.workspace_steps() {
        let known = workspaces.entry(&step.workspace).or_default();
        match &step.what {
            WorkspaceChange::Forked { agent, .. } => known.0 = Some(agent.clone()),
            WorkspaceChange::Edited { .. } => known.1 += 1,
            WorkspaceChange::Merged { .. } => {}
            WorkspaceChange::Discarded => discarded.push(Discarded {
                workspace: step.workspace.clone(),
                agent: known.0.clone(),
                edits: known.1,
            }),
        }
    }

    Ok(Retro {
        entries: all.len() as u64,
        edits: all.iter().filter(|e| made(e).is_some()).count() as u64,
        conflicts,
        refused,
        refused_by_kind,
        taken_back,
        discarded,
        failed_playtests,
        waiting: waiting(&all),
    })
}

/// The kind of a refused call, or `None` if the entry isn't one.
fn refusal_kind(event: &Event) -> Option<String> {
    let name = |value: serde_json::Value| value.as_str().unwrap_or_default().to_owned();
    Some(match event {
        Event::Conflicted { submit, .. } => {
            let request = if *submit { "submit" } else { "edit" };
            format!("{request}: conflict")
        }
        Event::SubmitStopped { .. } => "submit: stopped".into(),
        Event::Refused { request, code, .. } => {
            let request = name(serde_json::to_value(request).ok()?);
            let why = match code {
                Some(code) => name(serde_json::to_value(code).ok()?),
                None => "invalid".into(),
            };
            format!("{request}: {why}")
        }
        _ => return None,
    })
}

fn waiting(all: &[&Entry]) -> Waiting {
    let mut waiting = Waiting::default();
    let agent = |e: &Entry| e.by.as_ref().map(|by| by.agent.clone());
    for (i, e) in all.iter().enumerate() {
        let later = &all[i + 1..];
        match &e.event {
            Event::Said {
                thread,
                to: Recipient::Agent(to),
                ..
            } => {
                let answer = later.iter().find(|a| {
                    agent(a).as_ref() == Some(to)
                        && matches!(&a.event, Event::Said { thread: t, .. } if t == thread)
                });
                match answer {
                    Some(answer) => waiting.for_answers.add(e.time, answer.time),
                    None => waiting.unanswered.push(e.sequence),
                }
            }
            Event::Conflicted { .. } => {
                let merge = later
                    .iter()
                    .find(|m| agent(m) == agent(e) && matches!(m.event, Event::Merged { .. }));
                match merge {
                    Some(merge) => waiting.after_conflicts.add(e.time, merge.time),
                    None => waiting.never_merged.push(e.sequence),
                }
            }
            _ => {}
        }
    }
    waiting
}
