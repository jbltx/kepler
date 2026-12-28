//! `kepler retro`: what went wrong, counted from the log.

use std::collections::{BTreeMap, BTreeSet};

use kepler_hub::{Past, WorkspaceChange};
use kepler_protocol::{
    AgentId, Path, Sequence, ThreadId, WorkspaceId,
    hub::{Entry, Event, Link, Recipient, Refusal, UntrustedPath},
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
    /// Calls that were turned down: the conflicts, submits that stopped, every other refusal, and
    /// the calls that an agent's own program turned down before they reached the hub. Logs of
    /// older hubs only have the first two.
    pub refused: Vec<Entry>,
    /// How many of [`Retro::refused`] there are of each kind: the request, then why, such as
    /// `edit: notAllowed`, `submit: conflict` or `submit: invalid`. A call that never reached the
    /// hub names its tool, such as `block: badRequest`.
    pub refused_by_kind: BTreeMap<String, u64>,
    /// Threads that began on a value while another thread on it was still open.
    pub second_threads: Vec<SecondThread>,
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

/// A thread that began beside an open one. A thread is open on a value from the first message
/// that links it, until a change to it or a merge that links the thread.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SecondThread {
    /// The first message of the new thread.
    pub message: Sequence,
    pub thread: ThreadId,
    pub path: UntrustedPath,
    /// The thread that was open there.
    pub open: ThreadId,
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
    /// Messages to an agent that it never answered in their thread. Not the last word of a thread
    /// that the agent wrote in before, which answers it, nor one before a merge that links the
    /// thread, which settled it.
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
        second_threads: second_threads(&all),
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
        Event::TurnedDown { tool, code } => {
            let tool = name(serde_json::to_value(tool).ok()?);
            format!("{tool}: {}", name(serde_json::to_value(code).ok()?))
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
                let in_thread =
                    |a: &&&Entry| matches!(&a.event, Event::Said { thread: t, .. } if t == thread);
                let answer = later
                    .iter()
                    .filter(in_thread)
                    .find(|a| agent(a).as_ref() == Some(to));
                // The last word, to one who wrote in the thread before, answers them.
                let earlier = all[..i].iter().filter(in_thread);
                let is_reply = earlier.into_iter().any(|a| agent(a).as_ref() == Some(to));
                let is_last = later.iter().find(in_thread).is_none();
                let settled = later.iter().any(|m| match &m.event {
                    Event::Merged { links, .. } => links
                        .iter()
                        .any(|l| matches!(l, Link::Thread { thread: t } if t == thread)),
                    _ => false,
                });
                match answer {
                    Some(answer) => waiting.for_answers.add(e.time, answer.time),
                    None if (is_reply && is_last) || settled => {}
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

/// Each thread that began on a value while another one was open there. Oldest first.
fn second_threads(all: &[&Entry]) -> Vec<SecondThread> {
    let mut open: Vec<(Path, ThreadId)> = Vec::new();
    let mut begun = BTreeSet::new();
    let mut found = Vec::new();
    for e in all {
        match &e.event {
            Event::Said { thread, links, .. } => {
                let paths = links.iter().filter_map(|link| match link {
                    Link::Value { path, .. } => Some(path),
                    _ => None,
                });
                let paths: Vec<&Path> = paths.collect();
                if begun.insert(thread.clone()) {
                    let beside = paths.iter().find_map(|path| {
                        let other = open.iter().find(|(p, t)| t != thread && p.overlaps(path));
                        other.map(|(_, t)| (*path, t))
                    });
                    if let Some((path, other)) = beside {
                        found.push(SecondThread {
                            message: e.sequence,
                            thread: thread.clone(),
                            path: path.clone().into(),
                            open: other.clone(),
                        });
                    }
                }
                open.extend(paths.into_iter().map(|path| (path.clone(), thread.clone())));
            }
            Event::Merged { paths, links, .. } => {
                let closes = |t: &ThreadId| {
                    links
                        .iter()
                        .any(|l| matches!(l, Link::Thread { thread } if thread == t))
                };
                open.retain(|(p, t)| !closes(t) && !crate::touches(paths, p));
            }
            Event::ChangedOutside { paths, .. } => open.retain(|(p, _)| !crate::touches(paths, p)),
            _ => {}
        }
    }
    found
}
