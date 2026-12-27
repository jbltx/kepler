//! The workspace that an agent is in, for the commands and the tools.
//!
//! The hub wants its id with each request. An agent would have to keep that id in its context, and
//! lose it with that. So it is in the agent's [`Seat`]: after a fork, all goes to the workspace until
//! it is submitted or discarded.

use std::{io, path::Path};

use kepler_hub::{Answer, Client, Trouble};
use kepler_protocol::{
    AgentId, Pattern, Revision, SessionId, WorkspaceId,
    edit::Outcome,
    hub::{Code, Refusal, Reply, Request},
};

use crate::seat::Seat;

/// Stands for the one that the agent is in, until [`aim`] puts in its id.
pub fn current() -> WorkspaceId {
    WorkspaceId(String::new())
}

/// Sends a request to the workspace that the agent is in. The error is for the agent.
pub fn aim(request: &mut Request, current: Option<&WorkspaceId>) -> Result<(), &'static str> {
    match request {
        Request::Read { workspace, .. }
        | Request::List { workspace, .. }
        | Request::Edit { workspace, .. }
        | Request::Scenes { workspace }
        | Request::Playtest { workspace, .. } => *workspace = current.cloned(),
        Request::Settle { workspace, .. } => {
            *workspace = current
                .ok_or(
                    "you are in no workspace. Outside one, a conflict changed nothing: read the \
                     new values and edit again from their revision",
                )?
                .clone();
        }
        // The agent named another one, such as one whose `fork` was never answered.
        Request::Discard { workspace } if *workspace != self::current() => {}
        Request::Submit { workspace, .. } | Request::Discard { workspace } => {
            *workspace = current
                .ok_or("you are in no workspace. Fork first")?
                .clone();
        }
        Request::Fork {} if current.is_some() => {
            return Err("you are in a workspace already. Submit or discard it first");
        }
        _ => {}
    }
    Ok(())
}

/// Remembers where the agent is after an answer to such a request, and says so if its workspace is
/// gone.
///
/// This comes before the agent sees the answer, because it goes on from there.
pub fn follow(
    project: &Path,
    agent: &AgentId,
    current: Option<&WorkspaceId>,
    request: &Request,
    result: &mut Result<Reply, Refusal>,
) -> io::Result<()> {
    let now = match (request, &mut *result) {
        (Request::Fork {}, Ok(Reply::Forked { workspace, .. })) => Some(workspace),
        (Request::Discard { workspace }, _) if Some(workspace) != current => return Ok(()),
        (Request::Discard { .. }, Ok(_)) => None,
        (
            Request::Submit { .. },
            Ok(Reply::Edited {
                outcome: Outcome::Applied { .. },
            }),
        ) => None,
        // It is gone: these requests find nothing else missing.
        (
            Request::Read { .. }
            | Request::List { .. }
            | Request::Edit { .. }
            | Request::Settle { .. }
            | Request::Scenes { .. }
            | Request::Playtest { .. }
            | Request::Submit { .. }
            | Request::Discard { .. },
            Err(refusal),
        ) if refusal.code == Code::NotFound && current.is_some() => {
            refusal.message += ". You are in the project itself again";
            None
        }
        _ => return Ok(()),
    };
    Seat::enter(project, agent, now.as_deref())
}

/// Sends a request. Before a look into a workspace, it also asks where the project is.
pub fn call<'a>(
    client: &mut Client,
    session: &SessionId,
    request: Request,
    mut inside: Option<Inside<'a>>,
) -> Result<(Answer, Option<Inside<'a>>), Trouble> {
    let mut news = Vec::new();
    if let Some(inside) = &mut inside
        && matches!(
            request,
            Request::Read { .. } | Request::List { .. } | Request::Playtest { .. }
        )
        // Any name does. The answer has the revision, and the hub only looks into one folder.
        && let Ok(documents) = Pattern::parse("-")
    {
        let ask = Request::List {
            documents,
            workspace: None,
        };
        let (result, inbox) = client.call(Some(session), ask)?;
        news = inbox;
        if let Ok(Reply::Documents { revision, .. }) = result {
            inside.project = Some(revision);
        }
    }
    let (result, inbox) = client.call(Some(session), request)?;
    news.extend(inbox);
    Ok(((result, news), inside))
}

/// A request that was about a workspace.
#[derive(Clone, Copy)]
pub struct Inside<'a> {
    pub workspace: &'a WorkspaceId,
    request: &'a Request,
    /// Where the project was just before a look into the workspace.
    project: Option<Revision>,
}

impl<'a> Inside<'a> {
    pub fn new(request: &'a Request, current: Option<&'a WorkspaceId>) -> Option<Self> {
        let is_inside = matches!(
            request,
            Request::Read { .. }
                | Request::List { .. }
                | Request::Edit { .. }
                | Request::Settle { .. }
                | Request::Scenes { .. }
                | Request::Playtest { .. }
                | Request::Submit { .. }
                | Request::Brief {}
        );
        let workspace = current.filter(|_| is_inside)?;
        Some(Self {
            workspace,
            request,
            project: None,
        })
    }

    /// Why a look into the workspace showed something old, and what to do.
    ///
    /// Without a conflict, the workspace is at least where the project was before.
    pub fn hint(self, reply: &Reply) -> Option<String> {
        let (Reply::Values { revision, .. }
        | Reply::Documents { revision, .. }
        | Reply::Played { revision, .. }
        | Reply::Unplayable { revision, .. }) = reply
        else {
            return None;
        };
        let project = self.project.filter(|project| project > revision)?;
        Some(format!(
            "This is old: your workspace stays at revision {}, and the project is at {}. Others \
             changed what your workspace read or changed. `submit` names these conflicts, and \
             merges nothing until you settle them.",
            revision.0, project.0
        ))
    }

    /// Says what an answer means there. `text` is what it says anywhere.
    pub fn explain(self, reply: &Reply, text: String) -> String {
        match (self.request, reply) {
            (
                Request::Edit { .. },
                Reply::Edited {
                    outcome: Outcome::Applied { revision },
                },
            ) => format!(
                "kept in your workspace, at revision {}. Nobody else sees it until you submit\n",
                revision.0
            ),
            (
                Request::Settle { .. },
                Reply::Edited {
                    outcome: Outcome::Applied { revision },
                },
            ) => format!(
                "settled in your workspace, which is at revision {} now. `submit` it when you \
                 are ready\n",
                revision.0
            ),
            (
                _,
                Reply::Edited {
                    outcome: Outcome::Conflict { revision, .. },
                },
            ) => format!(
                "{text}To settle it, call `settle` with base {0} and each of these paths: `theirs` \
                 drops what your workspace changed there, `mine` keeps it. A whole document \
                 stands for all paths in it. Your other changes stay. Or send an edit with base \
                 {0} that names all these paths, in `reads` or `changes`.\n",
                revision.0
            ),
            (_, Reply::Brief { .. }) => format!(
                "{text}you are in a workspace. What you read and edit is there until you submit \
                 or discard it\n"
            ),
            (
                _,
                Reply::Values { .. }
                | Reply::Documents { .. }
                | Reply::Played { .. }
                | Reply::Unplayable { .. },
            ) => {
                let hint = self.hint(reply).map(|hint| hint + "\n");
                format!("in your workspace: {text}{}", hint.unwrap_or_default())
            }
            _ => text,
        }
    }
}
