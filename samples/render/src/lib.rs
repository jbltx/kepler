//! Small scenes that each show one feature of the renderer: materials, ambient occlusion, bloom
//! and HDR, anti-aliasing, a stage from data, and two views. Each runs in a window, in a browser
//! with `?sample=<name>`, and as a picture without a screen.
//!
//! A [`Sample`] is data: its switches, its dials and a function that gives the scene at a time.
//! [`look::passes`] turns the switches into post passes, and [`Drawer`] draws a frame with a panel
//! that lists them, and [`readout`] the stats of each frame. The split screen compares one stage: left of the line without it, right of
//! the line with it.

pub mod bench;
mod compose;
mod draw;
pub mod look;
mod panel;
pub mod readout;
pub mod samples;
pub mod shapes;
mod state;
#[cfg(target_arch = "wasm32")]
pub mod web;
pub mod window;

pub use draw::Drawer;
pub use state::{Dial, Kind, Play, Sample, Scene, State, Toggle};

/// What can go wrong, said for a person.
pub type Result<T = ()> = std::result::Result<T, Box<dyn std::error::Error>>;
