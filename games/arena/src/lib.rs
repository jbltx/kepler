//! The arena game, without a picture or a window: a hero who walks, two goblins, a fireball and lava.
//!
//! [`Setup`] reads the documents in `entities/`. [`Arena`] is a running game, one world with physics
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
//! 2. **Movement**: whether the player may walk now. Each goblin that sees somebody turns to it and
//!    walks there, see the [`chase`] module.
//! 3. **Physics** moves everybody to where they are at the end of the tick.
//! 4. **Regions**: who is inside there gets the effects, then who is not loses them.
//! 5. **Perception**: goblins look, each every few ticks, see the [`perception`] module.
//! 6. **Effects**: UGAS runs from the start of the tick to its end. Waits of abilities, periods and
//!    expiries happen at their own times in between. What a region applied counts from the start.

mod behavior;
pub mod chase;
mod clock;
mod explain;
mod game;
mod happened;
mod input;
pub mod perception;
mod regions;
mod setup;

pub use clock::ScriptClock;
pub use game::{Actor, Arena, BODY, GROUND, GROUND_POSITION, NotTaken, WALK_SPEED};
pub use happened::Happened;
pub use input::{Input, Keys};
/// Of a region in [`Setup::scene`].
pub use kepler_content::Shape as RegionShape;
pub use regions::on_ground;
pub use setup::{DOCUMENTS, Refused, Setup};
