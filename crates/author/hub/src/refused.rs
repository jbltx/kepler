//! Calls that the hub turned down go into the log, so that a retro can count them.
//!
//! An entry is small: who, the kind of request, the code and one path. The request's body and the
//! hub's message stay out, so an agent can't grow the log with text.

use kepler_protocol::{
    Path, SessionId,
    edit::Outcome,
    hub::{Asked, Author, Code, Event, Link, Refusal, Reply, Request, Tool},
};

use crate::{Hub, files::New};

/// What the log keeps of a call, if the hub refuses it.
#[derive(Clone, Debug)]
pub(crate) struct About {
    asked: Asked,
    path: Option<Path>,
    /// This call logged that it stopped, so its refusal is in the log already.
    stopped: bool,
}

impl About {
    pub fn new(asked: Asked) -> Self {
        Self {
            asked,
            path: None,
            stopped: false,
        }
    }

    /// The call logged that it stopped. Only this call: the last entry of the log can be the stop
    /// of an earlier one.
    pub fn stopped(self, stopped: bool) -> Self {
        Self { stopped, ..self }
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
            Request::Follow {
                link: Link::Value { path, .. },
                ..
            } => vec![path],
            _ => vec![],
        };
        Self {
            asked: request.asked(),
            path: one(&paths),
            stopped: false,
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
    /// Logs a call that the agent's own program turned down. It holds no text, so the log stays
    /// small.
    pub(crate) fn turned_down(
        &mut self,
        id: &SessionId,
        by: Author,
        tool: Tool,
        code: Code,
    ) -> Result<Reply, Refusal> {
        let event = Event::TurnedDown { tool, code };
        self.commit(New::by(id, by, event)).map(|()| Reply::Done)
    }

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
        if about.stopped {
            return;
        }
        let by = live.author();
        let refused = Event::Refused {
            request: about.asked,
            code,
            path: about.path.map(Into::into),
        };
        // The answer stays what it was, even if the log can't take this.
        let _ = self.commit(New::by(id, by, refused));
    }
}
