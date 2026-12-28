//! Types shared by the hub, the editor, replays and scripts.
//!
//! This crate only describes data. It opens no socket and holds no state.
//!
//! - [`path`]: how to name a document or a value inside one.
//! - [`edit`]: transactions on project data.
//! - [`hub`]: sessions, the ordered log, claims, messages and requests.
//! - [`playtest`]: scripts that play a game and check it.
//! - [`replay`]: what a replay file holds.
//!
//! The hub speaks JSON. JavaScript can't hold every 64-bit integer, so seeds and hashes are hex
//! strings there. Replays use the encoding of `kepler-ecs`, which has no field names. That is why
//! types in [`replay`] never skip a field.

pub mod edit;
pub mod hub;
mod id;
pub mod path;
pub mod playtest;
pub mod replay;
mod value;

pub use id::{
    AgentId, ClaimId, DecisionId, GameId, ReplayId, Revision, Sequence, SessionId, TaskId,
    ThreadId, WorkspaceId,
};
pub use path::{Document, Path, Pattern, Place};
pub use value::{
    Bytes, ContentHash, Data, Finite, InputValue, NonEmpty, Seconds, Seed, StateHash, Text,
};

/// Goes up when an older peer can't understand a newer one. Peers compare it when they connect.
pub const VERSION: u32 = 10;
