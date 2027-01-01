//! Runs gameplay scripts.
//!
//! A script is a Rust crate that uses `kepler-sdk`. It is built as wasm while people and agents edit
//! it, and as native code for release. Both must give the same bits, which the tests of
//! `kepler-sdk` check.
//!
//! With the feature `wasm`, wasmtime runs the wasm. If the engine itself is wasm, in a browser, the
//! browser's own WebAssembly engine does, through `src/web.mjs`. The results and errors are the same,
//! because the limits are in the wasm of the script and not in the engine that runs it.
//!
//! `src/web.mjs` says how a page connects it. The page has to load every script before the first
//! tick, with [`Script::load`].
//!
//! A [`Script`] runs either build. The UGAS runtime implements [`ExecutionHost`] and [`TaskHost`]
//! for it. A game implements [`SystemHost`] to run systems over its world (decision 0013).
//! The rules for script authors, and what native code can't promise, are in `kepler-sdk`.
//!
//! [`Host`], [`Instance`] and what they use are the older and smaller interface of `gates/scripts`.

mod call;
#[cfg(feature = "wasm")]
mod count;
mod error;
#[cfg(feature = "wasm")]
mod imports;
mod native;
#[cfg(feature = "wasm")]
mod prepare;
mod script;
mod system;
#[cfg(feature = "wasm")]
mod value;
#[cfg(all(feature = "wasm", not(target_arch = "wasm32")))]
mod wasm;
#[cfg(feature = "wasm")]
mod wasm_script;
#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
mod web;

pub use call::{Change, Effect, ITEM_COST, MAX_BYTES, Parameter};
#[cfg(feature = "wasm")]
pub use count::MAX_DEPTH;
pub use error::{Error, Failure};
pub use kepler_sdk::{
    CaptureTime,
    abi::{Action, Ask, Gameplay, Operation},
};
#[cfg(feature = "wasm")]
pub use prepare::MAX_PAGES;
#[cfg(feature = "wasm")]
pub use script::Loading;
pub use script::{
    Calculation, Capture, Cause, ExecutionHost, Outcome, Script, Side, Step, System, SystemHost,
    Task, TaskHost, Wake,
};
pub use system::{Access, Play, Space, Table, Values};
#[cfg(feature = "wasm")]
pub use value::{Saved, Value};
#[cfg(all(feature = "wasm", not(target_arch = "wasm32")))]
pub use wasm::{Engine, Instance, Module};
#[cfg(feature = "wasm")]
pub use wasm_script::FUEL;
#[cfg(all(feature = "wasm", target_arch = "wasm32"))]
pub use web::Engine;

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
