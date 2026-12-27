//! The workspace that an agent is in, for the commands and the tools.
//!
//! The hub wants its id with each request. An agent would have to keep that id in its context, and
//! lose it with that. So it is in the agent's [`Seat`]: after a fork, all goes to the workspace until
//! it is submitted or discarded.

use std::{io, path::Path};

use kepler_protocol::{
    AgentId, WorkspaceId,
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
        | Request::Edit { workspace, .. } => *workspace = current.cloned(),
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

/// A request that was about a workspace.
#[derive(Clone, Copy)]
pub struct Inside<'a> {
    pub workspace: &'a WorkspaceId,
    request: &'a Request,
}

impl<'a> Inside<'a> {
    pub fn new(request: &'a Request, current: Option<&'a WorkspaceId>) -> Option<Self> {
        let is_inside = matches!(
            request,
            Request::Read { .. }
                | Request::List { .. }
                | Request::Edit { .. }
                | Request::Submit { .. }
                | Request::Brief {}
        );
        let workspace = current.filter(|_| is_inside)?;
        Some(Self { workspace, request })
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
                _,
                Reply::Edited {
                    outcome: Outcome::Conflict { revision, .. },
                },
            ) => format!(
                "{text}To settle it, send an edit with base {} that names all these paths, in \
                 `reads` or `changes`. It replaces what your workspace changed at them, so write \
                 that again if you still want it. Your other changes stay.\n",
                revision.0
            ),
            (_, Reply::Brief { .. }) => format!(
                "{text}you are in a workspace. What you read and edit is there until you submit \
                 or discard it\n"
            ),
            (_, Reply::Values { .. } | Reply::Documents { .. }) => {
                format!("in your workspace: {text}")
            }
            _ => text,
        }
    }
}
