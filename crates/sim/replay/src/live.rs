//! What a host that runs a game live tells the pages that show it.
//!
//! The host owns the run. A page gets the state once, as [`Start`] and then the bytes of the world,
//! and after that each tick as a [`Step`]: the inputs of that tick and the hash after it. The page
//! runs the same ticks and checks each hash, so it can't show another run than the host's. Its own
//! inputs go to the host, which puts them into the journal at its tick. They come back in a step.

use serde::{Deserialize, Serialize};

/// The first message to a page. The next one holds the world's bytes at this tick, before any input
/// of the tick.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Start {
    pub start: u64,
    /// Of the state in those bytes.
    pub hash: u64,
}

/// One tick of the host's run.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Step<I> {
    /// The tick that the inputs go to. The tick after it ends with `hash`.
    pub tick: u64,
    pub inputs: Vec<I>,
    pub hash: u64,
}
