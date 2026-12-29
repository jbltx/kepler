//! Particle effects that agents can author and check.
//!
//! An [`Effect`] is a TOML document: how particles spawn, start, change and look, in named
//! modifiers whose numbers can be expressions of a small safe language (see [`expr`]). The same
//! document runs on the CPU, step by step from its seed ([`Run`]), and on the graphics card as
//! compute shaders generated from it ([`Particles`]).
//!
//! An effect also declares its [`Target`]s: how long it lasts, how many particles live at its
//! peak, how high and wide it goes, its colours and its share of the screen. [`measure`] runs it
//! headless and gives a [`Report`], [`check`] lists each target it misses with the field to
//! change, and [`Report::summary`] says in one line what it did. An agent changes the document
//! until nothing misses.
//!
//! Presentation only: particles never touch the state of the game. See `docs/render/effects.md`.

mod doc;
mod error;
pub mod expr;
mod gpu;
mod measure;
pub mod shader;
pub mod sim;
pub mod sort;
mod target;

pub use doc::{
    Blend, Effect, Init, MOST, Modifier, Position, Render, Spawn, Velocity, default_view, hex,
    parse_hex, to_linear, to_srgb,
};
pub use error::Error;
pub use gpu::Particles;
pub use measure::{LONGEST, PIXELS, Report, SAMPLE_STEPS, measure};
pub use sim::{Particle, Run, STEP};
pub use target::{Measure, Miss, Target, check};
