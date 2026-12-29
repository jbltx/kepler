//! Skinned glTF models, their clips, and which clip a character plays.
//!
//! A [`Model`] comes from a GLB or `.gltf` file. [`Model::pose`] samples a clip at a time, and
//! [`Model::skin`] moves the vertices with the joints of that pose, on the CPU. [`Clips`] maps what
//! a character does in the game, a [`Doing`], to a clip of its model by name, so that new models
//! drop in without code.
//!
//! All of it is for the picture. A pose never goes back into the simulation, so it can't change a
//! state hash. It still uses only `kepler-math` and `+ - * /`, so that a pose has the same bits
//! natively and as wasm, and a test can compare them.

mod clips;
mod glb;
mod ik;
mod image;
mod markers;
mod matrix;
mod pose;
mod share;

pub use clips::{Animator, CLIPS, Clips, Doing, Signs, TICKS_PER_SECOND};
pub use glb::Error;
pub use ik::{FADE, Hint, Ik};
pub use markers::{Constraint, FEET, Kind, Marker, Miss, Play};
pub use matrix::Matrix;
pub use pose::{Pose, Skinned, Trs};

use kepler_math::Vec3;
use std::sync::Arc;

/// A small model for tests and for the demo until the real ones come: a box of two bones, with a
/// clip for each [`Doing`]. `tests/fixture.rs` makes it.
pub const TEST_FIGURE: &[u8] = include_bytes!("../fixtures/two-bones.glb");

/// What a GLB file holds that a picture needs: nodes, skins, triangles, pictures and clips.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub nodes: Vec<Node>,
    /// Each parent before its children.
    pub order: Vec<usize>,
    pub skins: Vec<Skin>,
    pub parts: Vec<Part>,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: Option<String>,
    pub parent: Option<usize>,
    /// Where it is without a clip.
    pub rest: Trs,
    /// A node that glTF places with a matrix. Clips can't move it.
    pub matrix: Option<Matrix>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    /// Nodes.
    pub joints: Vec<usize>,
    /// One for each joint: from the model to the joint at rest.
    pub inverse_bind: Vec<Matrix>,
}

/// One glTF primitive: triangles with one material.
#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// The node of its mesh. A skinned part ignores where that node is, as glTF says.
    pub node: usize,
    pub skin: Option<usize>,
    pub positions: Vec<Vec3>,
    pub normals: Vec<Vec3>,
    /// Four joints of the skin and their weights for each vertex. Empty without a skin.
    pub joints: Vec<[u16; 4]>,
    pub weights: Vec<[f32; 4]>,
    /// Three for each triangle, counterclockwise.
    pub indices: Arc<[u32]>,
    /// sRGB, from the material's base color factor.
    pub color: [u8; 3],
    /// From the material's roughness factor: 0 a mirror, 1 chalk. 1 without one, as glTF says.
    pub roughness: f32,
    /// From the material's metallic factor: 0 not metal, 1 metal. 1 without one, as glTF says.
    pub metalness: f32,
    /// Where each vertex is on the pictures of its material, from `TEXCOORD_0`. Empty without one.
    pub uvs: Arc<[[f32; 2]]>,
    /// The material's pictures. Each needs [`Part::uvs`].
    pub textures: Textures,
}

/// The pictures of a material that a picture of the game draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Textures {
    /// sRGB, times [`Part::color`].
    pub base_color: Option<Image>,
    /// A normal in the space of the surface: X along U, Y against V, as glTF says.
    pub normal: Option<Image>,
    /// Linear: roughness in green and metalness in blue, times [`Part::roughness`] and
    /// [`Part::metalness`].
    pub metallic_roughness: Option<Image>,
}

/// A decoded picture: four bytes for each pixel, red, green, blue and alpha, row by row from the
/// top. Parts that share one share its bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<[u8]>,
}

/// A glTF animation.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub name: String,
    /// The last time of its keys, in seconds.
    pub seconds: f32,
    pub channels: Vec<Channel>,
    /// What it promises about points on its bones. [`Model::mark`] gives them.
    pub markers: Vec<Marker>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Channel {
    pub node: usize,
    pub path: Path,
    pub interpolation: Interpolation,
    /// Seconds, rising.
    pub times: Vec<f32>,
    /// A vector in `[x, y, z, _]` or a rotation in `[x, y, z, w]`. With
    /// [`Interpolation::CubicSpline`] three for each time: in-tangent, value, out-tangent.
    pub values: Vec<[f32; 4]>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    Translation,
    Rotation,
    Scale,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interpolation {
    Step,
    Linear,
    CubicSpline,
}

impl Model {
    /// # Errors
    /// If `bytes` aren't a GLB file this crate can read, or it refers to things it doesn't have.
    pub fn from_glb(bytes: &[u8]) -> Result<Self, Error> {
        if !glb::is_glb(bytes) {
            return Err(Error(
                "not a GLB file: glTF in JSON needs Model::from_gltf".into(),
            ));
        }
        glb::read(bytes, &mut |_| {
            Err("another file needs Model::from_gltf".into())
        })
    }

    /// Reads a GLB file or the JSON of a `.gltf` file. `files` gives the bytes of each file that
    /// one of its URIs names, relative to the model's folder, with `/` between folders and the `%`
    /// escapes decoded: such as `Box0.bin` or `textures/wood.png`. A `data:` URI needs none.
    ///
    /// # Errors
    /// If `bytes` aren't glTF 2.0 that this crate can read, it needs a feature that this crate
    /// doesn't have, or `files` fails.
    pub fn from_gltf(
        bytes: &[u8],
        mut files: impl FnMut(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, Error> {
        glb::read(bytes, &mut files)
    }

    /// The clip with this name. See [`Clips`] for names that differ a little.
    #[must_use]
    pub fn clip(&self, name: &str) -> Option<usize> {
        self.clips.iter().position(|c| c.name == name)
    }

    /// The lowest and highest corner of the parts at rest.
    #[must_use]
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let skinned = self.skin(&self.rest());
        let mut points = skinned.iter().flat_map(|s| s.positions.iter().copied());
        let first = points.next()?;
        Some(points.fold((first, first), |(low, high), p| {
            let pick = |f: fn(f32, f32) -> f32| {
                move |a: Vec3, b: Vec3| Vec3::new(f(a.x, b.x), f(a.y, b.y), f(a.z, b.z))
            };
            (
                pick(kepler_math::f32::min)(low, p),
                pick(kepler_math::f32::max)(high, p),
            )
        }))
    }
}
