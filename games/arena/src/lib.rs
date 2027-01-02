//! The arena game, without a picture or a window: a hero who walks, two goblins, a fireball and lava.
//!
//! [`Setup`] reads the documents in `legacy/entities/`. [`Arena`] is a running game, one world with physics
//! and UGAS in it. [`Keys`] turns the keys of a player into its [`Input`].
//!
//! ```
//! use kepler_arena::{Arena, DOCUMENTS, Keys, Setup};
//! use kepler_replay::Game;
//! use std::sync::Arc;
//!
//! let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
//! let mut keys = Keys::new(&setup);
//! let mut arena = Arena::new(&setup, 7);
//! let mana = arena.value("player-1", "Mana");
//! let health = arena.value("goblin-1", "Health");
//! for input in keys.set("Mouse.LeftButton", true) {
//!     arena.input(&input)?;
//! }
//! for _ in 0..60 {
//!     arena.tick()?;
//! }
//! assert!(arena.value("player-1", "Mana") < mana);
//! assert!(arena.value("goblin-1", "Health") < health);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Replays
//!
//! A `kepler_replay::Recorder` with [`Setup::header`] records a game. The header has a hash of all
//! documents, so a replay only plays with the documents that it was recorded with. `kepler replay`
//! and `kepler-editor` open the file.
//!
//! # The order of a tick
//!
//! Tick `t` goes from `t / 60` seconds to `(t + 1) / 60`.
//!
//! 1. **Input**, before the tick, in the order it comes. A press tries its **abilities** at once: they
//!    pay, and run up to their first wait. They see everybody where the last tick left them.
//! 2. **Respawns**: the player stands up again at its spawn point if it is due, with a new life.
//! 3. **Movement**: whether the player may walk now. Each goblin that sees somebody turns to it and
//!    walks there, see the [`chase`] module. One that somebody drives does what it decided, see the
//!    [`minds`] module.
//! 4. **Physics** moves everybody to where they are at the end of the tick.
//! 5. **Regions**: who is inside there gets the effects, then who is not loses them.
//! 6. **Perception**: goblins look, each every few ticks, see the [`perception`] module.
//! 7. **Effects**: UGAS runs from the start of the tick to its end. Waits of abilities, periods and
//!    expiries happen at their own times in between. What a region applied counts from the start.
//! 8. **Deaths**: who has no Health left goes down. It gets the effect that grants `State.Dead`,
//!    and its body falls as a ragdoll. The player loses a life.
//! 9. **Outcome**: the round is lost when the player is down with no life left, and won when
//!    everybody on another team is down. The player gets the effect that grants `Round.Lost` or
//!    `Round.Won`.

mod behavior;
pub mod chase;
mod clock;
mod explain;
mod game;
mod happened;
mod input;
pub mod minds;
pub mod perception;
mod regions;
mod rounds;
mod setup;

pub use clock::ScriptClock;
pub use game::{Actor, Arena, BODY, GROUND, GROUND_POSITION, NotTaken, WALK_SPEED};
pub use happened::{Cued, Happened};
pub use input::{Input, Keys};
/// Of a region in [`Setup::scene`].
pub use kepler_content::Shape as RegionShape;
pub use minds::{
    Action, DEADLINE, Death, Decision, MOST_WORDS, RoundState, SAYS_FOR, Seen, Sight, Words,
};
pub use regions::on_ground;
pub use rounds::Outcome;
pub use setup::{DOCUMENTS, RENDER, Refused, SCREENS, Setup};

/// The numbers that arena's screens can show. `kepler-player` takes them from the hero.
pub const SCREEN_NUMBERS: [&str; 6] = [
    "health",
    "maxHealth",
    "mana",
    "maxMana",
    // Seconds until the fireball can fly again.
    "cooldown",
    // From 0 to 1: how much of the cooldown is over.
    "cooldownOver",
];

/// The flags that show or hide a part of a screen. `keys` is whether the menu of keys is open, and
/// `settings` the one of the quality presets. For each preset of `render/presets.toml`, such as
/// `low`, `lowHere` holds where it runs, `lowOn` while the renderer runs it, and `atLow` while the
/// menu points at it.
pub const SCREEN_FLAGS: [&str; 15] = [
    "won", "lost", "casting", "cooling", "ready", "noMana", "burning", "keys", "settings",
    "lowHere", "lowOn", "atLow", "highHere", "highOn", "atHigh",
];
