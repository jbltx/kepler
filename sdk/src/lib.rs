//! Write gameplay scripts in Rust.
//!
//! UGAS data covers most of a game. A script fills the gaps that the specification names: a damage
//! formula is an [`ExecCalc`], and a step of an ability that waits for something is a [`Task`].
//! Game logic that runs in each tick over the parts of the world it declares is a [`System`]: see
//! decision 0013.
//!
//! ```
//! #![no_std]
//!
//! use kepler_sdk::{Capture, ExecCalc, Execution, on_execution};
//!
//! struct Smite;
//!
//! impl ExecCalc for Smite {
//!     const SOURCE: &'static [Capture] = &[on_execution("Power")];
//!     const TARGET: &'static [Capture] = &[on_execution("Armor")];
//!
//!     fn execute(calc: &mut Execution) {
//!         let share = 100.0 / (100.0 + calc.target("Armor"));
//!         calc.add("Health", -calc.source("Power") * share);
//!     }
//! }
//!
//! kepler_sdk::script! {
//!     calculation "ExecCalc_Smite" = Smite;
//! }
//! # extern crate std;
//! # fn main() {}
//! ```
//!
//! A script crate is a plain library that depends on this one. `examples/combat` is a whole one.
//!
//! Build it as wasm like this. The engine resets a script's memory after each call, so a small stack
//! makes calls faster: Rust's default is 1 MiB.
//!
//! ```sh
//! cargo rustc --release --target wasm32-unknown-unknown --crate-type cdylib \
//!     -- -C link-arg=-zstack-size=32768
//! ```
//!
//! # One source, two builds
//!
//! The same crate runs as wasm while you edit it and as native code in a release. Both call the
//! same functions here, so both read, draw and write in the same order. A call that fails changes
//! nothing in the game. A release for browsers runs the wasm, with the same limits as the editor.
//!
//! | | wasm | native |
//! |---|---|---|
//! | NaN in a result or in state, unknown attribute, panic | the same error at the same point | the same |
//! | Too much handed to the engine | the same error at the same point | the same |
//! | Endless loop | stops at the same instruction everywhere | **hangs**: nothing counts instructions |
//! | Endless recursion | stops at the same call everywhere | **ends the program** |
//! | Too much memory of its own | an error | **ends the program**, or runs on |
//! | The bits of a NaN, as `to_bits` shows them | the same everywhere | **differ** between machines |
//! | A `static` that changes | an error, and the change is undone | **stays**: nothing notices |
//! | Panic with `panic = "abort"` | an error | **ends the program** |
//!
//! In one call, a script can hand the engine 1 MiB: names, texts, saved states and the message of a
//! panic. Each one costs its length in bytes and 64 more. A text parameter costs its length and 64
//! more too, each time the script reads it.
//!
//! So run a script as wasm before you ship it as native code.
//!
//! # Without `std`
//!
//! A script starts with `#![no_std]`. Rust's `std` can ask the machine for the time, a file or a
//! random number, and two players would get two answers. The compiler then refuses all of it, in
//! every build. The cook step refuses a script without that line, and one that uses `extern` to get
//! `std` back.
//!
//! | Instead of | use |
//! |---|---|
//! | `String`, `Vec`, `Box`, `vec!`, `format!` | the same, after `use kepler_sdk::prelude::*;` |
//! | `HashMap`, `HashSet`: their order is random | [`BTreeMap` and `BTreeSet`](alloc::collections) |
//! | `x.sqrt()`, `x.floor()`, `x.sin()` | `math::sqrt(x)` and the like, from [`math`] |
//! | another `std::...` | `core::...` or [`alloc`], if it's there |
//!
//! A `#[test]` in `src` has no `std` either. A test that needs it goes in the folder `tests`, which
//! is never a part of the script.
//!
//! # Keep the bits equal
//!
//! - Use [`math`] and not `f64::max` and the like: platforms can disagree there.
//! - Never use an address as a number, or print one with `{:p}`: it differs in each run of a native
//!   build. The cook step refuses a cast of a pointer or a function to a number, `{:p}`, and words
//!   such as `addr`. It can't see all: a pointer in a `BTreeMap` key, a `Hash` or a `Debug` is
//!   just as bad.
//! - `usize` has 32 bits in wasm. Use `u32` or `u64` for numbers that matter.
//! - An overflow of an integer panics or wraps, as the build says. Use `wrapping_add` and the like
//!   if you mean it.

#![no_std]

/// `String`, `Vec`, `BTreeMap` and all else that needs memory but no operating system.
pub extern crate alloc;

pub mod abi;
mod calc;
pub mod session;
mod state;
mod system;
mod task;
#[cfg(target_arch = "wasm32")]
#[doc(hidden)]
pub mod wasm;

pub use abi::Script;
pub use calc::{Capture, CaptureTime, ExecCalc, Execution, on_application, on_execution};
/// What Rust offers everywhere, but not in a crate without `std`.
pub mod prelude {
    pub use alloc::{
        borrow::ToOwned,
        boxed::Box,
        format,
        string::{String, ToString},
        vec,
        vec::Vec,
    };
}

/// Functions on `f64` with the same bits on every platform.
pub use kepler_math::f64 as math;
pub use state::{Reader, State, Writer};
pub use system::{Access, EffectHandle, Entity, Hit, Pose, System, Tick, component, resource};
pub use task::{Run, Task, Wake};

/// Says what a crate offers, under the names that the game's data uses. A crate has one.
///
/// It makes a constant `SCRIPT`, which a game with native scripts gives to the engine.
#[macro_export]
macro_rules! script {
    ($($kind:ident $name:literal = $type:ty;)*) => {
        pub const SCRIPT: $crate::Script = $crate::Script {
            entries: &[$($crate::abi::Entry::$kind::<$type>($name)),*],
        };

        $crate::script!(@exports);
    };
    // What the engine calls in a wasm build. It needs a `SCRIPT` next to it.
    (@exports) => {
        #[cfg(target_arch = "wasm32")]
        mod kepler_exports {
            use $crate::wasm::{self, Bump};

            #[global_allocator]
            // SAFETY: a program can have only one global allocator, and this one is private.
            static MEMORY: Bump = unsafe { Bump::new() };

            /// If a part of the script links `std`, this is a second one and the build fails.
            #[panic_handler]
            fn panic(info: &::core::panic::PanicInfo) -> ! {
                wasm::panic(info)
            }

            /// The number is `abi::VERSION`. The engine reads it from the name, so that it can
            /// refuse a script before it runs any of it.
            #[unsafe(export_name = "kepler_abi_1")]
            extern "C" fn version() {}

            #[unsafe(export_name = "kepler_describe")]
            extern "C" fn describe() {
                wasm::describe(super::SCRIPT);
            }

            #[unsafe(export_name = "kepler_heap")]
            extern "C" fn heap() -> u32 {
                wasm::heap()
            }

            #[unsafe(export_name = "kepler_run")]
            extern "C" fn run(entry: u32, cause: u32) {
                // SAFETY: only the engine can call this, and it resets the memory right after.
                unsafe { wasm::run(super::SCRIPT, &MEMORY, entry, cause) };
            }
        }
    };
}
