//! Passes over named targets, and the parts that post effects are made of.
//!
//! [`Passes`] lists targets and passes as plain data. Each pass is WGSL: a fragment shader that
//! covers its target, or a compute shader that writes it. [`Chain`] checks the list once and runs
//! it for each view of a frame. The primitives in [`Passes`]'s methods, such as
//! [`Passes::blur`] or [`Passes::edges`], are passes like any other, built from the same parts.
//!
//! See `docs/guide/render/post-effects.md` for which effects of games they make.

mod chain;
mod check;
mod preset;
mod primitives;
pub(crate) mod scene;
mod stage;
#[cfg(test)]
mod tests;

pub use chain::{Camera, Chain};
pub use preset::{Platform, Preset, Presets};
pub use primitives::{Edges, Kernel, Reduce, identity_lut, jitter};
pub use stage::{Listed, Stages};

use std::sync::Arc;

/// What every pass can call: colour, luma, sampling, depth and position, noise and sequences.
pub const LIBRARY: &str = include_str!("library.wgsl");

/// Comes before [`LIBRARY`]: the frame's numbers, the samplers and the full-screen vertex shader.
pub const PRELUDE: &str = include_str!("prelude.wgsl");

/// Light of the scene, linear and not limited to 1.
pub const COLOR: &str = "color";
/// As the depth buffer holds it: 0 at the near plane, 1 at the far one. See `linear_depth` in
/// [`LIBRARY`].
pub const DEPTH: &str = "depth";
/// Of the surfaces in the world, of length one. Zero for the sky.
pub const NORMALS: &str = "normals";
/// The [`Material`](crate::Material) of the surfaces: roughness in red, metalness in green, and 1
/// in alpha. Zero for the sky.
pub const SURFACE: &str = "surface";

/// The targets that the scene fills for each view. A pass can read them, and write [`COLOR`].
pub const INPUTS: [&str; 4] = [COLOR, DEPTH, NORMALS, SURFACE];

/// What a pixel holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// Four numbers in 16 bits each, which can be filtered.
    Color,
    /// One number in 32 bits, such as a depth. It can't be filtered: read it with `nearest` or
    /// `textureLoad`.
    Precise,
}

impl Format {
    pub(crate) fn wgpu(self) -> wgpu::TextureFormat {
        match self {
            Self::Color => wgpu::TextureFormat::Rgba16Float,
            Self::Precise => wgpu::TextureFormat::R32Float,
        }
    }

    pub(crate) fn storage(self) -> &'static str {
        match self {
            Self::Color => "rgba16float",
            Self::Precise => "r32float",
        }
    }
}

/// How large a target is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// The frame's size divided by this, at least one pixel.
    Frame(u32),
    /// Width and height in pixels.
    Fixed([u32; 2]),
    /// A cube of this many pixels on each side, such as a table of colours. Only a compute pass
    /// can write it.
    Volume(u32),
}

impl Size {
    /// Half as large on each side, at least one pixel.
    #[must_use]
    pub fn half(self) -> Self {
        match self {
            Self::Frame(d) => Self::Frame(d * 2),
            Self::Fixed([w, h]) => Self::Fixed([(w / 2).max(1), (h / 2).max(1)]),
            Self::Volume(n) => Self::Volume((n / 2).max(1)),
        }
    }

    /// In pixels, for a frame of `frame` pixels. The third number is the depth of a volume.
    #[must_use]
    pub fn pixels(self, [width, height]: [u32; 2]) -> [u32; 3] {
        match self {
            Self::Frame(d) => [(width / d.max(1)).max(1), (height / d.max(1)).max(1), 1],
            Self::Fixed([w, h]) => [w.max(1), h.max(1), 1],
            Self::Volume(n) => [n.max(1); 3],
        }
    }
}

/// A picture that passes write and read. Each view of a frame has its own.
#[derive(Clone, Debug, PartialEq)]
pub struct Target {
    /// A WGSL name, such as `bloom_half`.
    pub name: String,
    pub size: Size,
    pub format: Format,
    /// How many sizes it has, each half of the one before, as a pyramid of depth needs. A pass
    /// writes one of them, see [`Pass::level`].
    pub levels: u32,
    /// It keeps what it had at the end of the previous frame, for [`Which::Before`]. It can be
    /// written once in a frame.
    pub history: bool,
    /// What it holds from the start, such as a table of colours or a picture of noise, row by row
    /// and then layer by layer. Then no pass writes it.
    pub contents: Option<Arc<[[f32; 4]]>>,
}

impl Target {
    #[must_use]
    pub fn new(name: &str, size: Size, format: Format) -> Self {
        Self {
            name: name.into(),
            size,
            format,
            levels: 1,
            history: false,
            contents: None,
        }
    }
}

/// Which pixels of a target a pass reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// What the passes before wrote in this frame, all of its levels.
    Now,
    /// What it held at the end of the previous frame of this view. Only for a target with
    /// [`Target::history`]. Check `frame.history` before trusting it.
    Before,
    /// One level of it, from 0, as written in this frame.
    Level(u32),
}

/// A target that a pass reads, and the name the shader gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub name: String,
    pub target: String,
    pub which: Which,
}

/// How a pass draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A fragment shader that covers the target and gives its pixel at `@location(0)`.
    Fragment,
    /// A compute shader that writes `output`, a storage texture. The chain starts enough
    /// workgroups of the shader's `@workgroup_size` to cover the target.
    Compute,
}

/// One step: a shader that reads some targets and writes one.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    /// Shown in errors and in timings.
    pub label: String,
    /// WGSL, after [`PRELUDE`], the targets it reads and [`LIBRARY`].
    pub shader: Arc<str>,
    pub entry: String,
    pub kind: Kind,
    pub reads: Vec<Read>,
    pub writes: String,
    /// Which level of [`Pass::writes`].
    pub level: u32,
    /// What the shader finds in `values`.
    pub values: Vec<f32>,
}

impl Pass {
    /// A fragment pass that writes level 0 of `writes`.
    #[must_use]
    pub fn new(label: &str, shader: impl Into<Arc<str>>, entry: &str, writes: &str) -> Self {
        Self {
            label: label.into(),
            shader: shader.into(),
            entry: entry.into(),
            kind: Kind::Fragment,
            reads: vec![],
            writes: writes.into(),
            level: 0,
            values: vec![],
        }
    }

    /// Also reads all of `target`, as `name` in the shader.
    #[must_use]
    pub fn read(self, name: &str, target: &str) -> Self {
        self.read_from(name, target, Which::Now)
    }

    #[must_use]
    pub fn read_from(mut self, name: &str, target: &str, which: Which) -> Self {
        self.reads.push(Read {
            name: name.into(),
            target: target.into(),
            which,
        });
        self
    }

    #[must_use]
    pub fn values(mut self, values: &[f32]) -> Self {
        self.values = values.into();
        self
    }

    #[must_use]
    pub fn compute(mut self) -> Self {
        self.kind = Kind::Compute;
        self
    }

    #[must_use]
    pub fn level(mut self, level: u32) -> Self {
        self.level = level;
        self
    }
}

/// Targets and the passes that write them, in order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Passes {
    pub targets: Vec<Target>,
    pub passes: Vec<Pass>,
    /// Moves the camera inside a pixel each frame, see [`jitter`]. A pass that gathers frames,
    /// such as [`Passes::accumulate`], turns that into more detail.
    pub jitter: bool,
}

impl Passes {
    /// Adds a target, unless there is one of that name or it is one of the [`INPUTS`].
    pub fn target(&mut self, target: Target) -> &mut Self {
        if self.find(&target.name).is_none() && !INPUTS.contains(&target.name.as_str()) {
            self.targets.push(target);
        }
        self
    }

    pub fn pass(&mut self, pass: Pass) -> &mut Self {
        self.passes.push(pass);
        self
    }

    pub(crate) fn find(&self, name: &str) -> Option<&Target> {
        self.targets.iter().find(|t| t.name == name)
    }

    /// The size and format of a target, those of the frame for the scene's.
    pub(crate) fn shape(&self, name: &str) -> (Size, Format) {
        match self.find(name) {
            Some(t) => (t.size, t.format),
            None if name == DEPTH => (Size::Frame(1), Format::Precise),
            None => (Size::Frame(1), Format::Color),
        }
    }
}
