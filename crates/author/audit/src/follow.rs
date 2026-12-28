//! `kepler audit`: from a value or an edit back to the reasons for it.

use std::collections::BTreeSet;

use kepler_hub::{Past, WorkspaceChange};
use kepler_protocol::{
    DecisionId, Path, Revision, Sequence, TaskId, ThreadId, WorkspaceId,
    hub::{Clash, Code, Entry, Event, Link, Refusal, Untrusted, UntrustedPath},
};
use serde::{Deserialize, Serialize};

use crate::{Change, Changes, Target, Was, made, refusal, touches, was};

/// What the log says about a value or an edit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Audit {
    /// For a value: what it was at the revision asked for, or now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Was>,
    /// For an entry of the log that made no revision: that entry. Then there are no edits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry: Option<Entry>,
    /// Newest first. For a value, each edit that changed it up to that revision. Otherwise one.
    pub edits: Vec<Edit>,
}

/// One edit, and what the log links to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    /// The [`Event::Merged`] or [`Event::ChangedOutside`]: who, when, why and its own links.
    pub entry: Entry,
    /// For a value: what this edit changed there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Values>,
    /// The goal of the author's session then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goal: Option<Entry>,
    /// The author's claims on it that were held then, with their reasons.
    pub claims: Vec<Entry>,
    /// The edits in the workspace that this merged, oldest first.
    pub steps: Vec<WorkspaceEdit>,
    /// Threads that the edit links, and those with a message that links to a value it changed,
    /// before the next change there.
    pub threads: Vec<Thread>,
    /// Decisions that the edit or those threads link, and their withdrawals.
    pub decisions: Vec<Entry>,
    /// Tasks that the edit or those threads link, and what became of them.
    pub tasks: Vec<Entry>,
    /// The workspace's own conflicts before it merged, and those of others with this edit.
    pub conflicts: Vec<Entry>,
    /// What played on it: in its workspace after its last change there, then on the project until
    /// the next change. Not in a workspace that had changed it again.
    pub playtests: Vec<Entry>,
    /// The next change there, if it set back what this one changed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub taken_back: Option<Entry>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Values {
    pub before: Was,
    pub after: Was,
}

/// An edit in a workspace. Only its author saw it before the merge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEdit {
    /// Milliseconds since 1970.
    pub time: u64,
    pub base: Revision,
    pub paths: Vec<UntrustedPath>,
    pub why: Untrusted,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Thread {
    pub thread: ThreadId,
    /// The edit links it. Otherwise one of its messages links to a value that the edit changed.
    pub linked: bool,
    /// All of them, oldest first, also those after the edit: the replies that decided it may not
    /// link the value.
    pub messages: Vec<Entry>,
}

/// # Errors
/// [`Code::NotFound`] if the log has no such edit or entry, and what [`Past::value`] says.
pub fn audit(past: &Past, target: &Target) -> Result<Audit, Refusal> {
    let mut changes = Changes::default();
    let made_by = |wanted: &dyn Fn(&Entry) -> bool| {
        let found = past
            .entries()
            .rev()
            .find(|entry| made(entry).is_some() && wanted(entry));
        found.ok_or_else(|| refusal(Code::NotFound, "the log has no such edit"))
    };
    let entry = match target {
        Target::Value { path, at } => return value(past, &mut changes, path, *at),
        Target::Revision(revision) => made_by(&|entry| made(entry).unwrap().0 == *revision)?,
        Target::Time(time) => made_by(&|entry| entry.time <= *time)?,
        Target::Entry(sequence) => {
            let entry = past.entries().find(|entry| entry.sequence == *sequence);
            let entry =
                entry.ok_or_else(|| refusal(Code::NotFound, "the log has no such entry"))?;
            if made(entry).is_none() {
                return Ok(Audit {
                    value: None,
                    entry: Some(entry.clone()),
                    edits: vec![],
                });
            }
            entry
        }
    };
    let (revision, paths) = made(entry).unwrap();
    let scope: Vec<Path> = paths.iter().map(|p| p.untrusted_path.clone()).collect();
    let later = past.entries().filter_map(made);
    let later = later.filter(|(r, paths)| *r > revision && scope.iter().any(|p| touches(paths, p)));
    let until = later.map(|(r, _)| r).min();
    let mut taken_back = None;
    for path in &scope {
        let of = changes.of(past, path)?;
        if let Some(i) = of.iter().position(|c| c.entry.sequence == entry.sequence)
            && let Some(next) = of.get(i + 1).filter(|next| of[i].undone_by(next))
        {
            taken_back = Some(next.entry.clone());
            break;
        }
    }
    let mut edit = context(past, entry, &scope, until)?;
    edit.taken_back = taken_back;
    Ok(Audit {
        value: None,
        entry: None,
        edits: vec![edit],
    })
}

fn value<'a>(
    past: &'a Past,
    changes: &mut Changes<'a>,
    path: &Path,
    at: Option<Revision>,
) -> Result<Audit, Refusal> {
    let newest = past.entries().filter_map(made).map(|(r, _)| r).max();
    let at = at.unwrap_or(newest.unwrap_or_default());
    let now = was(past, path, at)?;
    let all: &[Change<'a>] = changes.of(past, path)?;
    let mut edits = Vec::new();
    for (i, change) in all.iter().enumerate().rev() {
        if change.revision > at {
            continue;
        }
        let next = all.get(i + 1);
        let scope = [path.clone()];
        let mut edit = context(past, change.entry, &scope, next.map(|next| next.revision))?;
        edit.value = Some(Values {
            before: change.before.clone(),
            after: change.after.clone(),
        });
        let next = next.filter(|next| change.undone_by(next));
        edit.taken_back = next.map(|next| next.entry.clone());
        edits.push(edit);
    }
    Ok(Audit {
        value: Some(now),
        entry: None,
        edits,
    })
}

/// Links that lead somewhere.
#[derive(Default)]
struct Leads {
    threads: BTreeSet<ThreadId>,
    decisions: BTreeSet<DecisionId>,
    tasks: BTreeSet<TaskId>,
}

impl Leads {
    fn add(&mut self, links: &[Link], threads: bool) {
        for link in links {
            match link {
                Link::Thread { thread } if threads => {
                    self.threads.insert(thread.clone());
                }
                Link::Decision { decision } => {
                    self.decisions.insert(decision.clone());
                }
                Link::Task { task } => {
                    self.tasks.insert(task.clone());
                }
                _ => {}
            }
        }
    }
}

fn context(
    past: &Past,
    entry: &Entry,
    scope: &[Path],
    until: Option<Revision>,
) -> Result<Edit, Refusal> {
    let (revision, _) = made(entry).unwrap();
    let (links, workspace) = match &entry.event {
        Event::Merged {
            links, workspace, ..
        } => (&links[..], workspace.as_ref()),
        _ => (&[][..], None),
    };
    let author = entry.by.as_ref().map(|by| &by.agent);
    let before: Vec<&Entry> = past
        .entries()
        .take_while(|e| e.sequence < entry.sequence)
        .collect();

    let in_it = |name: Option<&WorkspaceId>| name.is_some() && name == workspace;
    let steps: Vec<WorkspaceEdit> = past
        .workspace_steps()
        .iter()
        .filter(|step| in_it(Some(&step.workspace)) && step.after < entry.sequence)
        .filter_map(|step| match &step.what {
            WorkspaceChange::Edited {
                base,
                paths,
                why,
                links,
            } => Some(WorkspaceEdit {
                time: step.time.unwrap_or_default(),
                base: *base,
                paths: paths.clone(),
                why: why.clone(),
                links: links.clone(),
            }),
            _ => None,
        })
        .collect();

    let mut leads = Leads::default();
    leads.add(links, true);
    steps.iter().for_each(|step| leads.add(&step.links, true));
    let linked = leads.threads.clone();
    let links_here = |links: &[Link]| {
        links.iter().any(|link| {
            matches!(link, Link::Value { path, .. } if scope.iter().any(|p| p.overlaps(path)))
        })
    };
    let all: Vec<&Entry> = past.entries().collect();
    // A thread may decide a value after it changed, until the next change.
    let next = until.and_then(|until| {
        all.iter()
            .find(|e| made(e).is_some_and(|(r, _)| r == until))
    });
    let next = next.map(|e| e.sequence);
    for e in all
        .iter()
        .take_while(|e| next.is_none_or(|next| e.sequence < next))
    {
        if let Event::Said { thread, links, .. } = &e.event
            && links_here(links)
        {
            leads.threads.insert(thread.clone());
        }
    }
    let mut threads = Vec::new();
    for thread in &leads.threads {
        let messages: Vec<Entry> = all
            .iter()
            .filter(|e| matches!(&e.event, Event::Said { thread: t, .. } if t == thread))
            .map(|e| (*e).clone())
            .collect();
        threads.push(Thread {
            thread: thread.clone(),
            linked: linked.contains(thread),
            messages,
        });
    }
    for message in threads.iter().flat_map(|t| &t.messages) {
        if let Event::Said { links, .. } = &message.event {
            leads.add(links, false);
        }
    }

    let pick = |wanted: &dyn Fn(&Event) -> bool| -> Vec<Entry> {
        let found = all.iter().filter(|e| wanted(&e.event));
        found.map(|e| (*e).clone()).collect()
    };
    let decisions = pick(&|event| match event {
        Event::Decided { decision, .. } | Event::Withdrawn { decision, .. } => {
            leads.decisions.contains(decision)
        }
        _ => false,
    });
    let tasks = pick(&|event| match event {
        Event::TaskAdded { task } => leads.tasks.contains(&task.id),
        Event::TaskUpdated { task, .. } => leads.tasks.contains(task),
        _ => false,
    });

    let by_author = |e: &&&Entry| author.is_some() && e.by.as_ref().map(|by| &by.agent) == author;
    let mut goal = before.iter().rev().filter(by_author);
    let goal = goal.find(|e| matches!(e.event, Event::Opened { .. }));
    let released = |claim| {
        before
            .iter()
            .any(|e| matches!(&e.event, Event::Released { claim: c } if *c == claim))
    };
    let claims = before.iter().filter(by_author).filter(|e| match &e.event {
        Event::Claimed { claim } => {
            let hit = |path: &Path| claim.what.iter().any(|what| what.matches(path));
            scope.iter().any(hit) && !released(claim.id.clone())
        }
        _ => false,
    });

    let conflicts = pick(&|event| match event {
        Event::Conflicted {
            workspace: own,
            clashes,
            ..
        } => {
            let hit = |c: &Clash| {
                c.revision == revision && scope.iter().any(|p| p.overlaps(&c.path.untrusted_path))
            };
            in_it(own.as_ref()) || clashes.iter().any(hit)
        }
        _ => false,
    });
    let conflicts = conflicts.into_iter().filter(|e| {
        let own = matches!(&e.event, Event::Conflicted { workspace: w, .. } if in_it(w.as_ref()));
        !own || e.sequence < entry.sequence
    });

    // Whether a workspace changed it before a playtest, or after.
    let edited = |name: &WorkspaceId, played: Sequence, after: bool| {
        past.workspace_steps().iter().any(|step| {
            step.workspace == *name
                && (step.after >= played) == after
                && matches!(&step.what, WorkspaceChange::Edited { paths, .. }
                    if scope.iter().any(|p| touches(paths, p)))
        })
    };
    let playtests = all.iter().filter(|e| {
        let (played_on, own) = match &e.event {
            Event::Played {
                revision,
                workspace,
                ..
            }
            | Event::Unfinished {
                revision,
                workspace,
                ..
            } => (*revision, workspace.as_ref()),
            _ => return false,
        };
        match own {
            // Before the merge, on what it merged.
            Some(own) if in_it(Some(own)) => {
                e.sequence < entry.sequence && !edited(own, e.sequence, true)
            }
            // Another workspace that changed it again plays its own value.
            own => {
                played_on >= revision
                    && until.is_none_or(|until| played_on < until)
                    && !own.is_some_and(|own| edited(own, e.sequence, false))
            }
        }
    });

    Ok(Edit {
        entry: entry.clone(),
        value: None,
        goal: goal.map(|e| (*e).clone()),
        claims: claims.map(|e| (*e).clone()).collect(),
        steps,
        threads,
        decisions,
        tasks,
        conflicts: conflicts.collect(),
        playtests: playtests.map(|e| (*e).clone()).collect(),
        taken_back: None,
    })
}
