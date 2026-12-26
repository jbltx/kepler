//! Entities, components, snapshots and state hashes.
//!
//! The rule this crate exists for: after a restore, everything a system can observe is as it was,
//! row order and future entity ids included. The same ticks then give the same hashes.
//!
//! ```
//! use kepler_ecs::{Component, Schedule, World};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize)]
//! struct Height(f64);
//! impl Component for Height {
//!     const NAME: &str = "example.height";
//! }
//!
//! fn fall(world: &mut World) {
//!     for (_, height) in world.write::<Height>().iter_mut() {
//!         height.0 -= 1.0;
//!     }
//! }
//!
//! let mut schedule = Schedule::new();
//! schedule.add("fall", fall);
//!
//! let mut world = World::new();
//! world.register::<Height>();
//! let ball = world.spawn();
//! world.insert(ball, Height(10.0));
//!
//! let snapshot = world.save()?;
//! schedule.tick(&mut world)?;
//! let after = world.hash()?;
//!
//! world.load(&snapshot)?;
//! schedule.tick(&mut world)?;
//! assert_eq!(world.hash()?, after);
//! # Ok::<(), kepler_ecs::Error>(())
//! ```

pub mod codec;
mod column;
mod entity;
mod error;
mod schedule;
mod world;

pub use column::Column;
pub use entity::Entity;
pub use error::Error;
pub use schedule::{Schedule, System};
pub use world::{Component, Part, Resource, World};
