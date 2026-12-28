//! Running games where sessions with the role `player` drive characters.
//!
//! The hub knows no game, so the program that runs it gives a [`Stage`]. The hub decides who drives
//! which character: one character per session, one session per character, until the session ends.
//! The stage runs the game, says what a character perceives, and puts each decision into the game's
//! input journal at the tick when it comes. A replay of that journal needs no session.
//!
//! The stage also decides what happens without an answer: a decision holds for a deadline in ticks,
//! and then the character does what it does by itself. Ticks, so the run doesn't depend on how fast
//! a model answers, only on the tick of each decision, which the journal keeps.

use std::sync::{Arc, Mutex};

use kepler_protocol::{
    GameId,
    hub::{Code, Refusal},
};
use serde_json::Value;

/// Live games that sessions with the role `player` play in.
///
/// Its [`Refusal`]s reach the session as they are, so their messages must not quote the request.
pub trait Stage: Send {
    /// Whether a session can drive this character. Returns the deadline: how many ticks a decision
    /// holds.
    ///
    /// # Errors
    /// [`Code::NotFound`] for a game or a character that isn't there, [`Code::NotAllowed`] for one
    /// that can't be driven.
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal>;

    /// What the character perceives now, and the tick that it is from.
    ///
    /// # Errors
    /// As [`drive`](Self::drive), if the game or the character is gone.
    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal>;

    /// Gives the game a decision for the character before its next tick, and records it in the
    /// journal. Returns that tick.
    ///
    /// # Errors
    /// [`Code::BadRequest`] for an action that the game doesn't take. Then the journal has nothing.
    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal>;
}

/// So that the program that runs the game can tick it while the hub has it too.
impl<S: Stage + ?Sized> Stage for Arc<Mutex<S>> {
    fn drive(&mut self, game: &GameId, character: &str) -> Result<u64, Refusal> {
        lock(self)?.drive(game, character)
    }

    fn sense(&mut self, game: &GameId, character: &str) -> Result<(u64, Value), Refusal> {
        lock(self)?.sense(game, character)
    }

    fn act(&mut self, game: &GameId, character: &str, action: &Value) -> Result<u64, Refusal> {
        lock(self)?.act(game, character, action)
    }
}

fn lock<S: ?Sized>(stage: &Mutex<S>) -> Result<std::sync::MutexGuard<'_, S>, Refusal> {
    stage.lock().map_err(|_| Refusal {
        code: Code::Internal,
        message: "the game stopped".into(),
    })
}
