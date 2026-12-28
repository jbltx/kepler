//! Calls that the hub turned down go into the log, so that a retro can count them.
//!
//! An entry is small: who, the kind of request, the code and one path. The request's body and the
//! hub's message stay out, so an agent can't grow the log with text.

use kepler_protocol::{
    Path, Sequence, SessionId,
    edit::Outcome,
    hub::{Asked, Event, Refusal, Reply, Request},
};

use crate::{Hub, files::New};

/// What the log keeps of a call, if the hub refuses it.
#[derive(Clone, Debug)]
pub(crate) struct About {
    asked: Asked,
    path: Option<Path>,
}

impl About {
    pub fn new(asked: Asked) -> Self {
        Self { asked, path: None }
    }

    pub fn of(request: &Request) -> Self {
        let paths: Vec<&Path> = match request {
            Request::Read { paths, .. } => paths.iter().collect(),
            Request::ReadFile { document, .. } | Request::ReadText { document, .. } => {
                vec![document.path()]
            }
            Request::Edit { edit, .. } => edit.changes.iter().map(|c| c.path()).collect(),
            Request::Settle { paths, .. } => paths.iter().map(|settled| &settled.path).collect(),
            Request::ReadBlock { registry, .. } => vec![registry],
            _ => vec![],
        };
        Self {
            asked: request.asked(),
            path: one(&paths),
        }
    }
}

/// The one path of a call: the same path each time, or else the one document of them all.
fn one(paths: &[&Path]) -> Option<Path> {
    let (first, rest) = paths.split_first()?;
    if rest.iter().all(|path| path == first) {
        return Some((*first).clone());
    }
    let same_doc = rest.iter().all(|path| path.doc() == first.doc());
    same_doc.then(|| Path::parse(first.doc()).ok()).flatten()
}

impl Hub {
    /// Logs the answer to a call of a session if it is a refusal. A conflict is in the log
    /// already, and so is a submit that stopped.
    pub(crate) fn log_refused(
        &mut self,
        id: &SessionId,
        about: About,
        result: &Result<Reply, Refusal>,
    ) {
        let code = match result {
            Err(refusal) => Some(refusal.code),
            Ok(Reply::Edited {
                outcome: Outcome::Invalid { .. },
            }) => None,
            Ok(_) => return,
        };
        // A session that ended has nobody to name.
        let Some(live) = self.sessions.get(id) else {
            return;
        };
        let by = live.author();
        let last = self.state.after(Sequence(0)).last();
        let stopped = last.is_some_and(|line| {
            line.from.as_ref() == Some(id)
                && matches!(line.entry.event, Event::SubmitStopped { .. })
        });
        if about.asked == Asked::Submit && stopped {
            return;
        }
        let refused = Event::Refused {
            request: about.asked,
            code,
            path: about.path.map(Into::into),
        };
        // The answer stays what it was, even if the log can't take this.
        let _ = self.commit(New::by(id, by, refused));
    }
}
