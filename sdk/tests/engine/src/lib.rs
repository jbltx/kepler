//! A small game around the scripts of the tests. It writes down all that they do: results, errors,
//! limits and state hashes. Two engines that write the same text do the same.
//!
//! The tests run it natively, with wasmtime, and as wasm, with the WebAssembly of a browser.

mod game;
mod play;
mod shun;
mod systems;
mod warm;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use game::{DAMAGE, Game, THRESHOLD, fight};
pub use play::{Run, loaded, play};
pub use shun::shun;
pub use systems::{ORDER, pushed, systems};
pub use warm::warm;
