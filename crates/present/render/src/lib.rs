//! Draws a list of [`Thing`]s and [`Figure`]s, lit by one sun with shadows, as a [`View`] sees
//! them.
//!
//! It knows nothing about the simulation: it takes values and gives nothing back, so drawing can't
//! change state. [`Gpu`] is the graphics card, [`Screen`] a window to draw to and [`Canvas`] a
//! picture in memory. [`Overlay`] draws flat quads and glyphs over it, for the screens of a game.
//! [`Thing::blocks`] says whether a thing stands between two points, such as the eye and a label.

mod access;
mod gpu;
mod hit;
mod mesh;
mod overlay;
pub mod post;
mod renderer;
mod texture;
mod view;

pub use gpu::{Canvas, Error, Frame, Gpu, Screen};
pub use overlay::{Overlay, Quad};
pub use renderer::Renderer;
pub use view::View;

use kepler_math::{Transform, Vec3};
use std::sync::Arc;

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
    /// Light of its own: its colour times this is added, so that bloom spreads it, such as for
    /// fire. Only with post effects: the picture without them stays as it was.
    pub glow: f32,
}

/// A mesh of its own, such as a posed character. It is lit and casts shadows as a [`Thing`] does.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub at: Transform,
    /// The same on each axis.
    pub scale: f32,
    /// In its own space. One normal for each position.
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Three for each triangle, counterclockwise from the front.
    pub indices: Arc<[u32]>,
    /// sRGB, as in a picture editor. It multiplies [`Figure::base_color`].
    pub color: [u8; 3],
    /// Where each vertex is on its pictures. Empty without pictures.
    pub uvs: Arc<[[f32; 2]]>,
    /// The colors of its surface, sRGB.
    pub base_color: Option<Texture>,
    /// Normals in the space of the surface: X along U, Y against V, as glTF has them.
    pub normal: Option<Texture>,
}

/// A picture of four bytes for each pixel, red, green, blue and alpha, row by row from the top. The
/// renderer sends it to the graphics card the first time it sees these bytes, and keeps it until
/// nobody holds them.
#[derive(Clone, Debug, PartialEq)]
pub struct Texture {
    /// Width and height in pixels.
    pub size: [u32; 2],
    pub rgba: Arc<[u8]>,
}
