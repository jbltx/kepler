//! Draws a list of [`Thing`]s and [`Figure`]s, lit by one sun and many [`Light`]s, as a [`View`]
//! sees them. Lamps are culled in clusters, see [`cluster`], and shadows share an atlas, see
//! [`shadow`]. Each surface has a
//! [`Material`], lit by the GGX model of [`brdf`].
//!
//! It knows nothing about the simulation: it takes values and gives nothing back, so drawing can't
//! change state. [`Gpu`] is the graphics card, [`Screen`] a window to draw to and [`Canvas`] a
//! picture in memory. [`Overlay`] draws flat quads and glyphs over it, for the screens of a game.
//! [`Thing::blocks`] says whether a thing stands between two points, such as the eye and a label.
//! Light from all around comes from a sky made in code and from reflection probes, see [`ibl`].
//! [`Stats`] say what a frame cost, such as for an overlay.

mod access;
pub mod area;
pub mod brdf;
pub mod cluster;
mod cull;
mod gpu;
mod hit;
pub mod ibl;
mod light;
mod mesh;
mod overlay;
pub mod post;
mod renderer;
pub mod shadow;
mod skin;
mod stats;
mod texture;
mod view;

pub use gpu::{Canvas, Error, Frame, Gpu, Screen};
pub use ibl::Probe;
pub use light::{LIGHTS, temperature};
pub use overlay::{Batch, Made, Overlay, Quad};
pub use renderer::{Culling, Renderer};
pub use shadow::ShadowBudget;
pub use skin::{MorphTarget, Morphs, Skin};
pub use stats::{Culled, Heard, Stats, Times};
pub use view::{NEAR, View};

use kepler_math::{Quat, Transform, Vec3};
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
    pub material: Material,
}

impl Thing {
    /// The middle and radius of a sphere around it.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, f32) {
        let radius = match self.shape {
            Shape::Box { half } => half.length(),
            Shape::Sphere { radius } => radius,
            Shape::Capsule { half, radius } => half + radius,
        };
        (self.at.position, radius * turned(self.at.rotation))
    }
}

/// How a surface gives back light, as the metallic-roughness model of glTF has it. Other inputs of
/// the model, such as a clear coat, would go here too.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Material {
    /// From 0, a mirror, to 1, chalk. As glTF has it: the square of this is the `alpha` of GGX.
    pub roughness: f32,
    /// From 0, such as plastic, stone or skin, to 1, a metal. A metal takes its color from the
    /// surface's colour and has no diffuse light.
    pub metalness: f32,
}

impl Material {
    /// A plastic with a soft shine, which things and figures have unless they say otherwise.
    pub const PLAIN: Self = Self {
        roughness: 0.5,
        metalness: 0.0,
    };

    /// A metal of `roughness`.
    #[must_use]
    pub const fn metal(roughness: f32) -> Self {
        Self {
            roughness,
            metalness: 1.0,
        }
    }

    /// A surface that isn't metal, of `roughness`.
    #[must_use]
    pub const fn dielectric(roughness: f32) -> Self {
        Self {
            roughness,
            metalness: 0.0,
        }
    }

    /// Both between 0 and 1. Something that isn't a number becomes 0.
    #[must_use]
    pub fn clamped(self) -> Self {
        // `clamp` would keep a NaN.
        let unit = |x: f32| if x > 0.0 { x.min(1.0) } else { 0.0 };
        Self {
            roughness: unit(self.roughness),
            metalness: unit(self.metalness),
        }
    }
}

impl Default for Material {
    fn default() -> Self {
        Self::PLAIN
    }
}

/// A light: from a point all around or in a cone, or from far away as the sun. It casts shadows
/// when asked and the frame's budget has room, see [`shadow`]. See [`Renderer::set_lights`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// The middle of an area light. Doesn't matter for a [`Beam::Parallel`] light.
    pub at: Vec3,
    /// sRGB, as in a picture editor. [`temperature`] gives that of a black body, such as a bulb.
    pub color: [u8; 3],
    /// With 1, a white light lights a surface one metre away that faces it as much as a white sun
    /// would. It falls with the square of the distance. An area light gives out as much light
    /// in all as a bulb of the same strength, see [`area`].
    pub strength: f32,
    /// In metres. The light fades smoothly to nothing there, so that a lamp lights only what is
    /// near, and only the clusters it reaches read it. From the middle of an area light. Doesn't
    /// matter for a [`Beam::Parallel`] light.
    pub reach: f32,
    pub beam: Beam,
    /// Whether things cast its shadows: cascades for a parallel light, a cube for a bulb, one map
    /// for a spot, or a cube for a spot wider than [`shadow::WIDEST_SPOT`] and for an area light,
    /// whose shadows soften with its size. The frame's
    /// [`ShadowBudget`] decides which lights get them.
    pub shadows: bool,
    /// For a spot up to [`shadow::WIDEST_SPOT`]: the picture of [`Renderer::set_cookies`] that
    /// its light shines through, as through a window or leaves. Others leave it out.
    pub cookie: Option<u16>,
}

/// Where a [`Light`] shines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Beam {
    /// All around, as a bulb.
    Around,
    /// In a cone, as a spot or a torch. Angles are from the middle of the cone to its edge, in
    /// radians: full light inside `inner`, none beyond `outer`, a smooth change between.
    Cone {
        toward: Vec3,
        inner: f32,
        outer: f32,
    },
    /// From far away, along `toward`, the same everywhere, as the sun or the moon. With a
    /// strength of 1, a white one lights as much as a white sun. Every pixel reads every parallel
    /// light.
    Parallel { toward: Vec3 },
    /// From a lit rectangle around [`Light::at`], as a window or a screen: `size` metres wide
    /// along `across` and high across both, lit on the side that faces `toward`. See [`area`].
    Rectangle {
        toward: Vec3,
        across: Vec3,
        size: [f32; 2],
        /// Whether the rectangle itself shows, see [`Beam::shows`].
        visible: bool,
    },
    /// From a lit disc around [`Light::at`], lit on the side that faces `toward`. See [`area`].
    Disc {
        toward: Vec3,
        radius: f32,
        /// Whether the disc itself shows, see [`Beam::shows`].
        visible: bool,
    },
    /// From a lit tube around [`Light::at`], as a fluorescent tube: `length` metres along
    /// `along`, lit all around. See [`area`].
    Tube {
        along: Vec3,
        length: f32,
        radius: f32,
        /// Whether the tube itself shows, see [`Beam::shows`].
        visible: bool,
    },
}

impl Beam {
    /// Whether it shines from a surface, not from a point: a rectangle, a disc or a tube.
    #[must_use]
    pub fn is_area(&self) -> bool {
        matches!(
            self,
            Self::Rectangle { .. } | Self::Disc { .. } | Self::Tube { .. }
        )
    }

    /// Whether the shape of an area light is drawn, as a surface that gives out the light's own
    /// radiance, so that it looks as its shine on a mirror does and bloom spreads it. A light
    /// isn't a thing, so without this only its light and its shine show. Its front glows and its
    /// back is dark; the surface casts no shadow. Off, the picture is as before.
    #[must_use]
    pub fn shows(&self) -> bool {
        matches!(
            self,
            Self::Rectangle { visible: true, .. }
                | Self::Disc { visible: true, .. }
                | Self::Tube { visible: true, .. }
        )
    }
}

/// A mesh of its own, such as a posed character. It is lit and casts shadows as a [`Thing`] does,
/// with the material inputs of glTF. [`Figure::default`] is an empty one, at the origin, white and
/// opaque.
///
/// Figures of a frame with the same vertices, indices, pictures and look share one instanced draw:
/// only their place, turn, size, [`Figure::color`] and [`Figure::material`] may differ. Clones of one
/// figure share their buffers, which finds them fastest. Each figure that blends is a draw of its
/// own.
///
/// The figures of a shared draw draw before the next draw, which comes from the next figure that
/// shares with none before it. So of two opaque figures at exactly the same depth, the one that
/// shows may change with instancing: in A1, B, A2, where A1 and A2 share, A2 now draws before B
/// and shows. Surfaces at the same depth flicker as they move anyway; one that must show over
/// another, such as a decal, needs a depth bias.
#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub at: Transform,
    /// The same on each axis.
    pub scale: f32,
    /// In its own space. One normal for each position. A normal of length zero, as lines and
    /// points without normals have, is unlit: it shows its color as it is. Figures that share a
    /// mesh should share these too, as clones of one `Arc`: then finding them is a pointer test.
    pub positions: Arc<[Vec3]>,
    pub normals: Arc<[Vec3]>,
    /// Three for each triangle, counterclockwise from the front, two for each line, or one for each
    /// point: see [`Figure::topology`].
    pub indices: Arc<[u32]>,
    pub topology: Topology,
    /// sRGB, as in a picture editor. It multiplies [`Figure::base_color`].
    pub color: [u8; 3],
    /// Where each vertex is on its pictures. Empty without pictures.
    pub uvs: Arc<[[f32; 2]]>,
    /// The colors of its surface, sRGB.
    pub base_color: Option<Texture>,
    /// Normals in the space of the surface: X along U, Y against V, as glTF has them.
    pub normal: Option<Texture>,
    /// For the whole figure. [`Figure::surface`] multiplies it.
    pub material: Material,
    /// The metallic-roughness picture of glTF: roughness in green and metalness in blue, linear.
    pub surface: Option<Texture>,
    /// How much of the light from all around reaches the surface, in red, linear.
    pub occlusion: Option<Texture>,
    /// Light of its own, linear. It multiplies [`Figure::emissive_map`].
    pub emissive: [f32; 3],
    /// The colors of its own light, sRGB.
    pub emissive_map: Option<Texture>,
    /// Where each vertex is on the pictures whose [`Sampling::set`] is 1. Empty without.
    pub uvs1: Arc<[[f32; 2]]>,
    /// The color of each vertex, linear red, green, blue and alpha, which multiplies
    /// [`Figure::color`]. Empty for white.
    pub colors: Arc<[[f32; 4]]>,
    /// The alpha of [`Figure::color`]. See [`Figure::alpha`].
    pub opacity: f32,
    /// How the alpha of the color, its pictures and vertices shows.
    pub alpha: Alpha,
    /// Whether the back of its triangles shows too, lit as the front.
    pub double_sided: bool,
    /// How each of its pictures is read.
    pub sampling: Samplings,
    /// Joints that move its vertices on the graphics card, as the frame poses them. `None` draws
    /// the positions and normals as they are.
    pub skin: Option<Skin>,
}

impl Default for Figure {
    fn default() -> Self {
        Self {
            at: Transform {
                position: Vec3::ZERO,
                rotation: Quat::IDENTITY,
            },
            scale: 1.0,
            positions: Arc::from([]),
            normals: Arc::from([]),
            indices: Arc::from([]),
            topology: Topology::Triangles,
            color: [255; 3],
            uvs: Arc::from([]),
            base_color: None,
            normal: None,
            material: Material::PLAIN,
            surface: None,
            occlusion: None,
            emissive: [0.0; 3],
            emissive_map: None,
            uvs1: Arc::from([]),
            colors: Arc::from([]),
            opacity: 1.0,
            alpha: Alpha::Opaque,
            double_sided: false,
            sampling: Samplings::default(),
            skin: None,
        }
    }
}

/// What the indices of a [`Figure`] draw. Lines and points are one pixel wide and cast no shadows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Topology {
    #[default]
    Triangles,
    Lines,
    Points,
}

/// How the alpha of a [`Figure`] shows, as glTF's `alphaMode` says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Alpha {
    /// It doesn't.
    #[default]
    Opaque,
    /// Nothing where alpha is below `cutoff`, opaque elsewhere.
    Mask { cutoff: f32 },
    /// What is behind shows through. Such figures are drawn after the others, the farthest
    /// first, and don't hide what is drawn after them.
    Blend,
}

/// How each picture of a [`Figure`] is read.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Samplings {
    pub base_color: Sampling,
    /// Its [`Sampling::strength`] scales the normals of the picture across the surface.
    pub normal: Sampling,
    pub surface: Sampling,
    /// Its [`Sampling::strength`] says how much of the occlusion shows.
    pub occlusion: Sampling,
    pub emissive: Sampling,
}

/// How a picture is read: which UVs, how they are moved, and how pixels are mixed and repeated.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampling {
    /// 0 for [`Figure::uvs`], 1 for [`Figure::uvs1`].
    pub set: u8,
    /// `[a, b, c, d, e, f]` reads the point `(a u + b v + c, d u + e v + f)` of the picture for
    /// UVs `(u, v)`.
    pub transform: [f32; 6],
    /// Along U, then V.
    pub wrap: [Wrap; 2],
    /// Where a pixel of the picture covers more than one of the screen.
    pub magnify: Filter,
    /// Where it covers less.
    pub minify: Filter,
    /// Between the smaller copies of the picture, or `None` to read only the picture itself.
    pub mipmaps: Option<Filter>,
    /// See [`Samplings`]. 1 for the others.
    pub strength: f32,
}

impl Default for Sampling {
    /// The UVs as they are, smooth, repeated.
    fn default() -> Self {
        Self {
            set: 0,
            transform: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
            wrap: [Wrap::Repeat; 2],
            magnify: Filter::Linear,
            minify: Filter::Linear,
            mipmaps: Some(Filter::Linear),
            strength: 1.0,
        }
    }
}

/// What a picture shows beyond its edges.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wrap {
    Repeat,
    /// Repeated, every other one mirrored.
    Mirror,
    /// The pixels of its edge.
    Clamp,
}

/// How a picture is read between pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Filter {
    Nearest,
    Linear,
}

impl Figure {
    /// The middle and radius of a sphere around it, as it stands.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, f32) {
        self.placed(self.own_sphere())
    }

    /// A sphere around its own positions, as [`sphere`] finds it, where the figure stands.
    #[must_use]
    pub(crate) fn placed(&self, (middle, radius): (Option<Vec3>, f32)) -> (Vec3, f32) {
        let Some(middle) = middle else {
            return (self.at.position, 0.0);
        };
        let scale = self.scale.abs() * turned(self.at.rotation);
        (
            self.at.position + self.at.rotation.rotate(middle * self.scale),
            radius * scale,
        )
    }
}

/// The middle of the box around `positions` and the radius of a sphere there that holds them:
/// no middle without positions. Figures that share a mesh share this too, so it is found once.
#[must_use]
pub(crate) fn sphere(positions: &[Vec3]) -> (Option<Vec3>, f32) {
    let Some(&first) = positions.first() else {
        return (None, 0.0);
    };
    let (low, high) = positions.iter().fold((first, first), |(l, h), p| {
        (
            Vec3::new(l.x.min(p.x), l.y.min(p.y), l.z.min(p.z)),
            Vec3::new(h.x.max(p.x), h.y.max(p.y), h.z.max(p.z)),
        )
    });
    let middle = (low + high) * 0.5;
    let radius = positions
        .iter()
        .map(|&p| (p - middle).length())
        .fold(0.0, f32::max);
    (Some(middle), radius)
}

/// How much longer a turn by `q` makes a vector, as the shader turns it: 1 for a quaternion of
/// length one, and at most its squared length.
fn turned(q: kepler_math::Quat) -> f32 {
    (q.x * q.x + q.y * q.y + q.z * q.z + q.w * q.w).max(1.0)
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

/// `source`, which reads a depth with several samples, made to read one with 1 sample instead
/// unless `multisampled`. Its loads then give the sample index as the level, always 0.
pub(crate) fn depth_source(source: &str, multisampled: bool) -> String {
    if multisampled {
        source.to_owned()
    } else {
        source
            .replace("texture_depth_multisampled_2d", "texture_depth_2d")
            .replace("textureNumSamples(depth)", "1u")
    }
}
