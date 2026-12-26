//! Runs gameplay scripts.
//!
//! A script is a Rust crate that uses `kepler-sdk`. It is built as wasm while people and agents edit
//! it, and as native code for release. Both must give the same bits, which the tests of
//! `kepler-sdk` check.
//!
//! A [`Script`] runs either build. The UGAS runtime implements [`ExecutionHost`] and [`TaskHost`]
//! for it. The rules for script authors, and what native code can't promise, are in `kepler-sdk`.
//!
//! [`Host`], [`Instance`] and what they use are the older and smaller interface of `gates/scripts`.

mod call;
mod error;
mod native;
mod script;
#[cfg(feature = "wasm")]
mod state;
#[cfg(feature = "wasm")]
mod wasm;
#[cfg(feature = "wasm")]
mod wasm_script;

pub use call::{Change, Effect, ITEM_COST, MAX_BYTES, Parameter};
pub use error::{Error, Failure};
pub use kepler_sdk::{
    CaptureTime,
    abi::{Action, Operation},
};
pub use script::{
    Calculation, Capture, Cause, ExecutionHost, Outcome, Script, Side, Step, Task, TaskHost, Wake,
};
#[cfg(feature = "wasm")]
pub use wasm::{Engine, Instance, MAX_PAGES, Module, Saved, Value};
#[cfg(feature = "wasm")]
pub use wasm_script::FUEL;

/// What a script of `gates/scripts` can do to the game.
pub trait Host {
    fn count(&self) -> i32;
    /// `None` if there is no such entity or attribute.
    fn attr(&self, entity: i32, index: i32) -> Option<f64>;
    /// Returns whether there is such an entity and attribute.
    fn set_attr(&mut self, entity: i32, index: i32, value: f64) -> bool;
    /// The next random number in `[0, 1)`, from a stream in the world.
    fn roll(&mut self) -> f64;
}
