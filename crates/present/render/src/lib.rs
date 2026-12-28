//! Draws a list of [`Thing`]s, lit by one sun with shadows, as a [`View`] sees them.
//!
//! It knows nothing about the simulation: it takes values and gives nothing back, so drawing can't
//! change state. [`Gpu`] is the graphics card, [`Screen`] a window to draw to and [`Canvas`] a
//! picture in memory. [`Overlay`] draws flat quads and glyphs over it, for the screens of a game.

mod access;
mod gpu;
mod mesh;
mod overlay;
mod renderer;
mod view;

pub use gpu::{Canvas, Error, Frame, Gpu, Screen};
pub use overlay::{Overlay, Quad};
pub use renderer::Renderer;
pub use view::View;

use kepler_math::{Transform, Vec3};

/// Centred on its thing. Lengths are in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box {
        half: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Along Y. `half` is half the length of the straight part.
    Capsule {
        half: f32,
        radius: f32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thing {
    pub shape: Shape,
    pub at: Transform,
    /// sRGB, as in a picture editor.
    pub color: [u8; 3],
    /// Squares of one metre in two shades. They show that a ball rolls, and how large a floor is.
    pub squares: bool,
}
