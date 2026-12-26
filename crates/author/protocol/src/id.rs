use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! names {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    )*};
}

names! {
    /// A durable identity. It outlives its sessions.
    AgentId,
    /// One agent, editor or player at work. The hub makes it hard to guess: it is also the key.
    SessionId,
    TaskId,
    ClaimId,
    /// A decision. Others refer to it, and its author can withdraw it.
    DecisionId,
    ThreadId,
    /// A session's own fork of the project.
    WorkspaceId,
    /// A running game.
    GameId,
    ReplayId,
}

macro_rules! counters {
    ($($(#[$doc:meta])* $name:ident),* $(,)?) => {$(
        $(#[$doc])*
        #[derive(
            Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub u64);
    )*};
}

counters! {
    /// A place in the hub's log. Each entry has the next number.
    Sequence,
    /// A state of the project. Each merged edit makes the next one.
    Revision,
}
