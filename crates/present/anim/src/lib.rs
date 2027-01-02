//! Skinned glTF models, their clips, and which clip a character plays.
//!
//! A [`Model`] comes from a GLB or `.gltf` file. [`Model::pose`] samples a clip at a time, and
//! [`Model::skin`] moves the vertices with the joints of that pose, on the CPU. [`Clips`] maps what
//! a character does, a [`Doing`] of the project's [`States`], to a clip of its model by name, so
//! that new models drop in without code.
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

pub use clips::{Animator, Clips, Doing, States, TICKS_PER_SECOND, When};
pub use glb::Error;
pub use ik::{FADE, Hint, Ik};
pub use markers::{Constraint, FEET, Kind, Marker, Miss, Play};
pub use matrix::Matrix;
pub use pose::{Pose, Rig, Skinned, Trs};

use kepler_math::Vec3;
use std::sync::Arc;

/// A small model for tests and for the demo until the real ones come: a box of two bones, with the
/// clips `idle`, `walk`, `cast`, `hit` and `death`. `tests/fixture.rs` makes it.
pub const TEST_FIGURE: &[u8] = include_bytes!("../fixtures/two-bones.glb");

/// What a glTF file holds that a picture needs: nodes, skins, meshes, pictures, clips, cameras and
/// lights.
#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    pub nodes: Vec<Node>,
    /// Each parent before its children.
    pub order: Vec<usize>,
    pub skins: Vec<Skin>,
    pub parts: Vec<Part>,
    pub clips: Vec<Clip>,
    /// The cameras of the nodes that the scene shows. Each looks along -Z of its node, Y up.
    pub cameras: Vec<Camera>,
    /// The lights of `KHR_lights_punctual` on the nodes that the scene shows. Each shines along -Z
    /// of its node.
    pub lights: Vec<Light>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    pub name: Option<String>,
    pub parent: Option<usize>,
    /// Where it is without a clip.
    pub rest: Trs,
    /// A node that glTF places with a matrix. Clips can't move it.
    pub matrix: Option<Matrix>,
    /// How much of each morph target of its mesh it shows without a clip. Empty without targets.
    pub weights: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Skin {
    /// Nodes.
    pub joints: Vec<usize>,
    /// One for each joint: from the model to the joint at rest.
    pub inverse_bind: Vec<Matrix>,
}

/// One glTF primitive: triangles, lines or points with one material.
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
    /// Three for each triangle, counterclockwise, two for each line, or one for each point: see
    /// [`Part::mode`].
    pub indices: Arc<[u32]>,
    pub mode: Mode,
    /// sRGB, from the material's base color factor.
    pub color: [u8; 3],
    /// The alpha of the base color factor: 1 is opaque. See [`Part::alpha`].
    pub opacity: f32,
    /// How [`Part::opacity`], the alpha of the pictures and of [`Part::colors`] show.
    pub alpha: Alpha,
    /// Whether its back faces show too, lit as their front. Only for triangles.
    pub double_sided: bool,
    /// Light of its own, linear, from the material's emissive factor. It multiplies
    /// [`Textures::emissive`].
    pub emissive: [f32; 3],
    /// From the material's roughness factor: 0 a mirror, 1 chalk. 1 without one, as glTF says.
    pub roughness: f32,
    /// From the material's metallic factor: 0 not metal, 1 metal. 1 without one, as glTF says.
    pub metalness: f32,
    /// Where each vertex is on the pictures of its material, from `TEXCOORD_0`. Empty without one.
    pub uvs: Arc<[[f32; 2]]>,
    /// The same from `TEXCOORD_1`, for the pictures whose [`Map::set`] is 1. Empty without one.
    pub uvs1: Arc<[[f32; 2]]>,
    /// The color of each vertex from `COLOR_0`, linear red, green, blue and alpha. It multiplies
    /// the base color. Empty without one.
    pub colors: Arc<[[f32; 4]]>,
    /// The material's pictures. Each needs the UVs of its [`Map::set`].
    pub textures: Textures,
    /// Morph targets: what each adds to the vertices, times its weight in a [`Pose`].
    pub targets: Vec<Target>,
    /// Whether [`Part::normals`] are the flat normals of its triangles, made because the file has
    /// none. Each triangle then has its own three vertices, and a [`Pose`] that morphs it takes
    /// the normals of the morphed faces, as blending the targets' normals wouldn't give them.
    pub flat: bool,
}

/// What a morph target adds to each vertex of its [`Part`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Target {
    /// One for each vertex.
    pub positions: Vec<Vec3>,
    /// One for each vertex, or empty if the target leaves the normals alone.
    pub normals: Vec<Vec3>,
}

/// What a [`Part`]'s indices draw. glTF's strips, fans and loops come as lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Mode {
    #[default]
    Triangles,
    Lines,
    Points,
}

/// How the alpha of a [`Part`] shows, as glTF's `alphaMode` says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Alpha {
    /// Alpha doesn't show.
    #[default]
    Opaque,
    /// Where alpha is below the cutoff there is nothing, elsewhere it is opaque.
    Mask { cutoff: f32 },
    /// What is behind shows through, as much as alpha is below 1.
    Blend,
}

/// The pictures of a material that a picture of the game draws.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Textures {
    /// sRGB, times [`Part::color`].
    pub base_color: Option<Map>,
    /// A normal in the space of the surface: X along U, Y against V, as glTF says. Its
    /// [`Map::strength`] scales X and Y.
    pub normal: Option<Map>,
    /// Linear: roughness in green and metalness in blue, times [`Part::roughness`] and
    /// [`Part::metalness`].
    pub metallic_roughness: Option<Map>,
    /// Linear: in red, how much of the light from all around reaches the surface. Its
    /// [`Map::strength`] says how much of that shows.
    pub occlusion: Option<Map>,
    /// sRGB, times [`Part::emissive`].
    pub emissive: Option<Map>,
}

/// A picture of a material, and how to read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Map {
    pub image: Image,
    /// 0 for [`Part::uvs`], 1 for [`Part::uvs1`].
    pub set: u8,
    pub sampler: Sampler,
    /// From `KHR_texture_transform`: `[a, b, c, d, e, f]` gives the point `(a u + b v + c,
    /// d u + e v + f)` of the picture for UVs `(u, v)`. [`Map::IDENTITY`] without one.
    pub transform: [f32; 6],
    /// The `scale` of a normal picture or the `strength` of an occlusion picture. 1 for others.
    pub strength: f32,
}

impl Map {
    pub const IDENTITY: [f32; 6] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0];
}

/// How a picture is read between and beyond its pixels, as a glTF sampler says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Sampler {
    /// Along U, then V.
    pub wrap: [Wrap; 2],
    /// Where a pixel of the picture covers more than one of the screen.
    pub magnify: Filter,
    /// Where it covers less.
    pub minify: Filter,
    /// Between the smaller copies of the picture, or `None` to read only the picture itself.
    pub mipmaps: Option<Filter>,
}

impl Default for Sampler {
    /// What glTF leaves to the reader: smooth, with smaller copies, repeated.
    fn default() -> Self {
        Self {
            wrap: [Wrap::Repeat; 2],
            magnify: Filter::Linear,
            minify: Filter::Linear,
            mipmaps: Some(Filter::Linear),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wrap {
    Repeat,
    Mirror,
    Clamp,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Filter {
    Nearest,
    Linear,
}

/// A glTF camera on a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub node: usize,
    pub projection: Projection,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Projection {
    /// `y_fov` in radians, from the bottom to the top. Without `aspect`, that of the picture.
    /// Without `far`, it sees without end.
    Perspective {
        y_fov: f32,
        aspect: Option<f32>,
        near: f32,
        far: Option<f32>,
    },
    /// Half the width and half the height that it sees.
    Orthographic {
        x_mag: f32,
        y_mag: f32,
        near: f32,
        far: f32,
    },
}

/// A light of `KHR_lights_punctual` on a node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    pub node: usize,
    pub kind: LightKind,
    /// Linear.
    pub color: [f32; 3],
    /// Candela for a point or a spot, lux for a directional light.
    pub intensity: f32,
    /// Where it ends, in the units of the model. `None` reaches without end.
    pub range: Option<f32>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LightKind {
    /// From far away, as the sun.
    Directional,
    /// All around, as a bulb.
    Point,
    /// In a cone. Angles from the middle to the edge, in radians: full light inside `inner`, none
    /// beyond `outer`.
    Spot { inner: f32, outer: f32 },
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
    /// How it changes the weights of the morph targets of nodes.
    pub morphs: Vec<Morph>,
    /// Whether the picture plays it again and again. [`Clips::fit`] says it.
    pub loops: bool,
}

/// A channel of a clip that sets the weights of the morph targets of a node.
#[derive(Clone, Debug, PartialEq)]
pub struct Morph {
    pub node: usize,
    pub interpolation: Interpolation,
    /// Seconds, rising.
    pub times: Vec<f32>,
    /// The weight of each target at each time, target after target. With
    /// [`Interpolation::CubicSpline`] three sets for each time: in-tangents, values, out-tangents.
    pub values: Vec<f32>,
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
