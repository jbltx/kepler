//! Records a run and plays it again. A replay holds what the run depends on, its inputs, some
//! snapshots and the state hash of each tick. Played again with the same build and content, each
//! hash must be equal, on every platform.
//!
//! ```
//! use kepler_replay::ugas::{Input, Scene, Ugas};
//! use kepler_replay::{Header, Recorder, Replay, play};
//!
//! let scene: Scene = serde_json::from_str(r#"{
//!     "effects": [{"name": "GE_Burn", "duration": {"seconds": 3.0},
//!                  "period": {"seconds": 0.5},
//!                  "modifiers": [{"attribute": "Health", "operation": "add", "value": -5.0}]}],
//!     "controllers": [{"name": "GC_Walker", "attributes": [{"name": "Health", "base": 100.0}]}],
//!     "entities": [{"name": "walker", "controller": "GC_Walker"}]
//! }"#)?;
//! let seed = 7;
//! let header = Header { build: 1, content: scene.hash()?, scripts: 0, seed };
//!
//! let mut recorder = Recorder::new(Ugas::new(&scene, seed)?, header, 60);
//! recorder.input(Input::Apply { effect: "GE_Burn".into(), to: "walker".into(), level: None })?;
//! recorder.advance(70)?;
//! let (replay, game) = recorder.finish()?;
//! assert_eq!(game.observe("walker.Health")?, 90.0);
//!
//! let bytes = replay.to_bytes()?;
//! let replay = Replay::<Input>::from_bytes(&bytes)?;
//! replay.fits(&header)?;
//! let fresh = || Ugas::new(&scene, replay.header.seed).unwrap();
//! let again = play(&replay, fresh(), fresh)?;
//! assert_eq!(again.observe("walker.Health")?, 90.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod diff;
mod file;
pub mod live;
mod run;
pub mod ugas;
pub mod why;

pub use diff::{Difference, Differences, Place, Reading, Shared, Value, compare, differences};
pub use file::{
    FORMAT, Header, Origin, Refused, Replay, Snapshot, Timed, Unreadable, What, game_of, is_replay,
};
pub use run::{Diverged, Fork, Game, Recorder, play, seek};

/// The build of a replay [`Header`]: the version of the engine, which all its crates share. It is
/// the same on every platform, so that a run recorded on one plays on the others.
#[must_use]
pub fn build() -> u64 {
    xxhash_rust::xxh3::xxh3_64(concat!("kepler ", env!("CARGO_PKG_VERSION")).as_bytes())
}
