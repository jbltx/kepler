//! The editor's connection to the project's hub, as one more session.
//!
//! The editor asks, and the hub answers. A thread does the waiting, so that the window never does.

use std::{
    num::NonZeroU32,
    path::Path as Folder,
    sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    thread,
    time::Duration,
};

use kepler_hub::Client;
use kepler_protocol::{
    AgentId, Document, Path, Pattern, Revision, Sequence, SessionId, Text, VERSION,
    edit::{Edit, Outcome},
    hub::{Entry, Link as Evidence, Reply, Request, Role},
};
use serde_json::Value;

/// How often the editor looks for news when nobody asks anything.
const LOOK: Duration = Duration::from_millis(250);
/// Entries in one answer. The hub may send fewer.
const PAGE: NonZeroU32 = NonZeroU32::new(500).unwrap();

/// What the editor wants from the hub.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// What the log holds after what the editor saw.
    News,
    Documents,
    Read(Document),
    Edit(Edit),
    /// The value behind a link, as it was then.
    Follow(Evidence),
}

/// What came back.
#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Entries(Vec<Entry>),
    Documents(Vec<Path>),
    /// A whole document. `None` if there is none, or if it isn't data.
    Read {
        document: Document,
        revision: Revision,
        value: Option<Value>,
    },
    Edited(Outcome),
    Followed {
        path: Path,
        revision: Revision,
        value: Option<Value>,
    },
    /// The hub refused, or it is gone. Written by the hub or by the editor.
    Trouble(String),
}

/// A session of the hub, and where the editor is in its log.
pub struct Link {
    client: Client,
    session: SessionId,
    seen: Sequence,
}

impl Link {
    /// Opens a session as `agent`, who must be a member of the project with this role.
    ///
    /// # Errors
    /// If no hub runs for the project, or it refuses the session.
    pub fn open(project: &Folder, agent: &str, role: Role) -> Result<Self, String> {
        let mut client = Client::connect(project).map_err(|e| e.to_string())?;
        let goal = Text::new("watch the hub, and change values in the editor").expect("a text");
        let open = Request::Open {
            version: VERSION,
            agent: AgentId(agent.into()),
            role,
            goal,
        };
        match client.call(None, open).map_err(|e| e.to_string())? {
            (Ok(Reply::Opened { session }), _) => Ok(Self {
                client,
                session: session.id,
                // From the start, to know who is there and what they hold.
                seen: Sequence(0),
            }),
            (Ok(other), _) => Err(format!("the hub answered {other:?}")),
            (Err(refusal), _) => Err(refusal.message),
        }
    }

    fn call(&mut self, request: Request) -> Result<Reply, String> {
        let (result, _) = self
            .client
            .call(Some(&self.session), request)
            .map_err(|e| e.to_string())?;
        result.map_err(|refusal| refusal.message)
    }

    /// Asks, and waits for the answer.
    pub fn answer(&mut self, ask: Ask) -> Heard {
        self.try_answer(ask).unwrap_or_else(Heard::Trouble)
    }

    fn try_answer(&mut self, ask: Ask) -> Result<Heard, String> {
        Ok(match ask {
            Ask::News => {
                let mut all = vec![];
                loop {
                    let request = Request::Log {
                        after: self.seen,
                        limit: PAGE,
                    };
                    let Reply::Entries { entries, next } = self.call(request)? else {
                        return Err("the hub answered something else".into());
                    };
                    self.seen = next;
                    if entries.is_empty() {
                        break;
                    }
                    all.extend(entries);
                }
                Heard::Entries(all)
            }
            Ask::Documents => {
                let documents = Pattern::parse("**").expect("a pattern");
                let request = Request::List {
                    documents,
                    workspace: None,
                };
                match self.call(request)? {
                    Reply::Documents { documents, .. } => Heard::Documents(documents),
                    _ => return Err("the hub answered something else".into()),
                }
            }
            Ask::Read(document) => {
                let request = Request::Read {
                    paths: vec![document.path().clone()].try_into().expect("one path"),
                    workspace: None,
                };
                match self.call(request)? {
                    Reply::Values {
                        revision,
                        mut values,
                    } => Heard::Read {
                        document,
                        revision,
                        value: values.pop().and_then(|read| read.value),
                    },
                    _ => return Err("the hub answered something else".into()),
                }
            }
            Ask::Edit(edit) => {
                let request = Request::Edit {
                    edit,
                    workspace: None,
                };
                match self.call(request)? {
                    Reply::Edited { outcome } => Heard::Edited(outcome),
                    _ => return Err("the hub answered something else".into()),
                }
            }
            Ask::Follow(link) => match self.call(Request::Follow {
                link,
                after: Sequence(0),
            })? {
                Reply::Values {
                    revision,
                    mut values,
                } => {
                    let read = values.pop().ok_or("the hub sent no value")?;
                    Heard::Followed {
                        path: read.path,
                        revision,
                        value: read.value,
                    }
                }
                _ => return Err("the hub answered something else".into()),
            },
        })
    }

    /// Ends the session, so that the hub releases what it holds at once.
    pub fn close(mut self) {
        let _ = self.call(Request::Close {});
        self.client.close();
    }
}

/// A link that works on its own thread. The editor never waits for it.
pub struct Connection {
    asks: Option<Sender<Ask>>,
    heard: Receiver<Heard>,
    thread: Option<thread::JoinHandle<()>>,
}

impl Connection {
    pub fn start(mut link: Link) -> Self {
        let (asks, received) = channel::<Ask>();
        let (tell, heard) = channel();
        let work = move || {
            loop {
                let ask = match received.recv_timeout(LOOK) {
                    Ok(ask) => ask,
                    Err(RecvTimeoutError::Timeout) => Ask::News,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let answer = link.answer(ask);
                // News that is empty says nothing.
                if answer == Heard::Entries(vec![]) {
                    continue;
                }
                if tell.send(answer).is_err() {
                    break;
                }
            }
            link.close();
        };
        Self {
            asks: Some(asks),
            heard,
            thread: thread::Builder::new().name("hub".into()).spawn(work).ok(),
        }
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    /// What arrived since the last time.
    pub fn heard(&self) -> Vec<Heard> {
        self.heard.try_iter().collect()
    }

    /// Waits for the next thing that arrives.
    #[cfg(test)]
    pub fn hears(&self, limit: std::time::Duration) -> Option<Heard> {
        self.heard.recv_timeout(limit).ok()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // The thread says goodbye to the hub, then ends.
        self.asks = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
