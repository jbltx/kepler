//! Runs gameplay scripts.
//!
//! A script is a Rust crate. It is built as wasm while people and agents edit it, and as native
//! code for release. Both must give the same bits, which `gates/scripts` checks.
//!
//! This is the start of the crate: the smallest interface that the trial scripts needed. The real
//! one comes with the script SDK.

#[cfg(feature = "wasm")]
mod state;
#[cfg(feature = "wasm")]
mod wasm;
#[cfg(feature = "wasm")]
pub use wasm::{Engine, Error, Instance, MAX_PAGES, Module, Saved, Value};

/// What a script can do to the game.
pub trait Host {
    fn count(&self) -> i32;
    /// `None` if there is no such entity or attribute.
    fn attr(&self, entity: i32, index: i32) -> Option<f64>;
    /// Returns whether there is such an entity and attribute.
    fn set_attr(&mut self, entity: i32, index: i32, value: f64) -> bool;
    /// The next random number in `[0, 1)`, from a stream in the world.
    fn roll(&mut self) -> f64;
}
