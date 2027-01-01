//! Fixed scenes whose state hashes every platform must agree on.
//!
//! The scenes add and remove things while they run, so a snapshot from another tick never holds the
//! same objects. `cargo xtask hash-compare` runs them natively and as wasm.

mod arena;
mod effects;
mod falling;
mod physics;
mod runtime;
#[cfg(target_arch = "wasm32")]
mod wasm;

// The crates' own tests run these too, natively.
#[path = "../../../games/arena/examples/arena_digest.rs"]
#[allow(dead_code)] // Only its steps.
mod arena_digest;
#[path = "../../../crates/sim/spatial/examples/region_digest.rs"]
#[allow(dead_code)] // Only its scenes.
mod region_digest;

use arena::Playtests;
use falling::{Queries, Regions};
use kepler_ecs::{Error, Schedule, World};

/// What `hash-compare` needs of a scene.
trait Play {
    /// How many ticks it has.
    fn ticks(&self) -> u64;
    fn world(&self) -> &World;
    fn world_mut(&mut self) -> &mut World;
    /// Runs one tick and returns the hash of the state, and of what the scene asks about it.
    fn tick(&mut self) -> Result<u64, Error>;
}

/// A scene that is all in one world and its systems.
struct Systems {
    world: World,
    schedule: Schedule,
    /// More to hash than the state.
    asks: fn(&World) -> Vec<u64>,
}

impl Play for Systems {
    fn ticks(&self) -> u64 {
        10_000
    }

    fn world(&self) -> &World {
        &self.world
    }

    fn world_mut(&mut self) -> &mut World {
        &mut self.world
    }

    fn tick(&mut self) -> Result<u64, Error> {
        self.schedule.tick(&mut self.world)?;
        Ok(mix(self.world.hash()?, &(self.asks)(&self.world)))
    }
}

pub struct Scene(Box<dyn Play>);

/// The names that [`Scene::new`] knows.
pub const NAMES: [&str; 8] = [
    "stack",
    "ragdolls",
    "characters",
    "queries",
    "regions",
    "effects",
    "arena",
    "runtime",
];

impl Scene {
    /// # Panics
    /// If there is no scene with this name.
    #[must_use]
    pub fn new(name: &str) -> Self {
        Self::make(name, true)
    }

    /// The same systems and types to load a snapshot into. What is in it doesn't matter.
    ///
    /// # Panics
    /// If there is no scene with this name.
    #[must_use]
    pub fn empty(name: &str) -> Self {
        Self::make(name, false)
    }

    fn make(name: &str, full: bool) -> Self {
        let systems = |(mut world, schedule), fill: fn(&mut World), asks| {
            if full {
                fill(&mut world);
            }
            Self(Box::new(Systems {
                world,
                schedule,
                asks,
            }))
        };
        match name {
            "queries" => Self(Box::new(Queries::new(full))),
            "regions" => Self(Box::new(Regions::new(full))),
            "effects" => systems(effects::empty(), effects::fill, effects::values),
            "arena" => Self(Box::new(Playtests::new())),
            // A snapshot replaces its whole world.
            "runtime" => Self(Box::new(runtime::Neutral::new())),
            _ => {
                let kind = NAMES[..3].iter().position(|n| *n == name);
                let kind = kind.unwrap_or_else(|| panic!("no scene `{name}`"));
                systems(physics::empty(kind), physics::fill, |_| vec![])
            }
        }
    }

    #[must_use]
    pub fn ticks(&self) -> u64 {
        self.0.ticks()
    }

    #[must_use]
    pub fn world(&self) -> &World {
        self.0.world()
    }

    pub fn world_mut(&mut self) -> &mut World {
        self.0.world_mut()
    }

    /// Runs one tick and returns the hash of the whole state, and of what the scene asks about it.
    ///
    /// # Errors
    /// If a NaN reached the state.
    pub fn tick(&mut self) -> Result<u64, Error> {
        self.0.tick()
    }
}

/// Adds words to a hash (FNV-1a). Without any, it stays the same.
fn mix(hash: u64, words: &[u64]) -> u64 {
    let bytes = words.iter().flat_map(|word| word.to_le_bytes());
    bytes.fold(hash, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn what_a_scene_asks_changes_its_hash() {
        assert_eq!(mix(5, &[]), 5);
        assert_ne!(mix(5, &[1, 2]), mix(5, &[2, 1]));
        let mut scene = Scene::new("effects");
        assert_ne!(scene.tick().unwrap(), scene.world().hash().unwrap());
    }

    /// A scene in which nothing happens would compare nothing.
    #[test]
    fn everything_happens_to_the_effects() {
        let mut scene = Scene::new("effects");
        let mut kinds = BTreeSet::new();
        let mut applied = BTreeSet::new();
        let mut values = BTreeSet::new();
        for _ in 0..3000 {
            scene.tick().unwrap();
            let events = scene.world().resource::<kepler_ugas::Events>();
            for event in events.as_slice() {
                let kind = format!("{:?}", event.kind);
                kinds.insert(kind.split(['(', ' ']).next().unwrap().to_owned());
                applied.insert(event.effect);
            }
            values.extend(effects::values(scene.world()));
        }
        let all = "Applied Executed Expired Merged Queued Refreshed Removed";
        assert_eq!(kinds.into_iter().collect::<Vec<_>>().join(" "), all);
        assert_eq!(applied.len(), effects::count());
        assert!(values.len() > 1000, "{}", values.len());
    }

    #[test]
    fn the_hero_of_the_arena_casts_burns_and_walks() {
        let mut playtests = Playtests::new();
        let (mut casts, mut burns) = (0, 0);
        let hero = |playtests: &Playtests| {
            let mut actors = playtests.arena.actors();
            let hero = actors.find(|a| a.is_player).unwrap();
            (hero.is_casting, hero.is_burning, hero.position.unwrap())
        };
        let (.., start) = hero(&playtests);
        while playtests.world().tick() < playtests.ticks() {
            playtests.tick().unwrap();
            let (is_casting, is_burning, _) = hero(&playtests);
            casts += u32::from(is_casting);
            burns += u32::from(is_burning);
        }
        assert!(casts > 20 && burns > 100, "{casts} {burns}");
        let (.., end) = hero(&playtests);
        assert!((end - start).x > 4.0, "{start:?} {end:?}");
    }
}
