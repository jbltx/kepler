//! Fixed scenes whose state hashes every platform must agree on.
//!
//! Each scene adds and removes bodies while it runs, so a snapshot from another tick never holds
//! the same objects. `cargo xtask hash-compare` runs them natively and as wasm.

mod physics;
#[cfg(target_arch = "wasm32")]
mod wasm;

use kepler_ecs::{Error, Schedule, World};

pub struct Scene {
    pub world: World,
    schedule: Schedule,
}

/// The names that [`Scene::new`] knows.
pub const NAMES: [&str; 3] = ["stack", "ragdolls", "characters"];

impl Scene {
    /// # Panics
    /// If there is no scene with this name.
    #[must_use]
    pub fn new(name: &str) -> Self {
        let mut scene = Self::empty(name);
        physics::fill(&mut scene.world);
        scene
    }

    /// The same systems and types without content, to load a snapshot into.
    ///
    /// # Panics
    /// If there is no scene with this name.
    #[must_use]
    pub fn empty(name: &str) -> Self {
        let kind = NAMES.iter().position(|n| *n == name);
        let (world, schedule) = physics::empty(kind.unwrap_or_else(|| panic!("no scene `{name}`")));
        Self { world, schedule }
    }

    /// Runs one tick and returns the hash of the whole state.
    ///
    /// # Errors
    /// If a NaN reached the state.
    pub fn tick(&mut self) -> Result<u64, Error> {
        self.schedule.tick(&mut self.world)?;
        self.world.hash()
    }
}
