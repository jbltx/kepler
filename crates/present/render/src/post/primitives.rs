//! The building blocks: each adds ordinary passes and targets to a [`Passes`].

use super::{DEPTH, Format, Pass, Passes, Size, Target, Which};
use std::sync::Arc;

const SEPARABLE: &str = include_str!("shaders/separable.wgsl");
const CONVOLVE: &str = include_str!("shaders/convolve.wgsl");
const DOWNSAMPLE: &str = include_str!("shaders/downsample.wgsl");
const UPSAMPLE: &str = include_str!("shaders/upsample.wgsl");
const DUAL: &str = include_str!("shaders/dual.wgsl");
const KAWASE: &str = include_str!("shaders/kawase.wgsl");
const COPY: &str = include_str!("shaders/copy.wgsl");
const EDGES: &str = include_str!("shaders/edges.wgsl");
const LUMINANCE: &str = include_str!("shaders/luminance.wgsl");
const REDUCE: &str = include_str!("shaders/reduce.wgsl");
const DEPTHS: &str = include_str!("shaders/depth.wgsl");
const BILATERAL: &str = include_str!("shaders/bilateral.wgsl");
const BILATERAL_UP: &str = include_str!("shaders/bilateral_up.wgsl");
const ACCUMULATE: &str = include_str!("shaders/accumulate.wgsl");
const GRADE: &str = include_str!("shaders/grade.wgsl");

/// Weights along a line, from `-radius` to `radius`. They add up to one.
#[derive(Clone, Debug, PartialEq)]
pub struct Kernel(Vec<f32>);

impl Kernel {
    /// A bell of width `sigma` pixels, cut at `radius`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // A radius is small.
    pub fn gaussian(radius: u32, sigma: f32) -> Self {
        let r = i64::from(radius);
        let sigma = sigma.max(1e-3);
        let weights = (-r..=r).map(|i| (-((i * i) as f32) / (2.0 * sigma * sigma)).exp());
        Self::normalized(weights.collect())
    }

    /// The same weight for each pixel from `-radius` to `radius`.
    #[must_use]
    pub fn boxed(radius: u32) -> Self {
        Self::normalized(vec![1.0; 2 * radius as usize + 1])
    }

    fn normalized(weights: Vec<f32>) -> Self {
        let sum: f32 = weights.iter().sum();
        Self(weights.into_iter().map(|w| w / sum).collect())
    }

    #[must_use]
    pub fn weights(&self) -> &[f32] {
        &self.0
    }

    #[must_use]
    pub fn radius(&self) -> u32 {
        u32::try_from(self.0.len() / 2).expect("a small kernel")
    }

    #[allow(clippy::cast_precision_loss)] // A radius is small.
    fn values(&self) -> Vec<f32> {
        std::iter::once(self.radius() as f32)
            .chain(self.0.iter().copied())
            .collect()
    }
}

/// What [`Passes::edges`] compares between pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edges {
    /// The brightness of a colour.
    Luma,
    /// The first number of each pixel.
    Value,
    /// The first number, relative to the pixel in the middle: a linear depth at any distance.
    Relative,
    /// The direction of the first three: normals.
    Direction,
}

/// What [`Passes::reduce`] keeps of the pixels it gathers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reduce {
    Average,
    Least,
    Most,
    /// The pixel at the top left of the block, as a pass that samples only that one sees it.
    First,
}

impl Reduce {
    /// What `reduce.wgsl` finds in `values[0]`.
    fn mode(self) -> f32 {
        match self {
            Self::Average => 0.0,
            Self::Least => 1.0,
            Self::Most => 2.0,
            Self::First => 3.0,
        }
    }
}

/// Where the camera is inside a pixel in frame `index`, in pixels from -0.5 to 0.5: the Halton
/// sequence in bases 2 and 3, 16 frames long. `halton` in the library gives the same numbers.
#[must_use]
pub fn jitter(index: u32) -> [f32; 2] {
    let i = index % 16 + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

#[allow(clippy::cast_precision_loss)] // Small numbers.
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0, 0.0);
    while index > 0 {
        f /= base as f32;
        r += f * (index % base) as f32;
        index /= base;
    }
    r
}

/// A table of `n` colours on each side that gives each colour back, for [`Passes::grade`]. Change
/// it to grade the colours. Red changes fastest, then green, then blue.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub fn identity_lut(n: u32) -> Arc<[[f32; 4]]> {
    let side = (n.max(2) - 1) as f32;
    let n = n.max(2);
    (0..n * n * n)
        .map(|i| {
            let [r, g, b] = [i % n, i / n % n, i / (n * n)].map(|c| c as f32 / side);
            [r, g, b, 1.0]
        })
        .collect()
}

impl Passes {
    /// Declares `name` like `like` unless it exists, and gives its size.
    fn like(&mut self, name: &str, like: &str) -> Size {
        let (size, format) = self.shape(like);
        self.sized(name, size, format)
    }

    fn sized(&mut self, name: &str, size: Size, format: Format) -> Size {
        self.target(Target::new(name, size, format));
        self.shape(name).0
    }

    /// Copies `from` to `to`, filtered when their sizes differ, times `factor`.
    pub fn copy(&mut self, from: &str, to: &str, factor: f32) -> &mut Self {
        self.like(to, from);
        self.pass(
            Pass::new("copy", COPY, "copy", to)
                .read("source", from)
                .values(&[factor]),
        )
    }

    /// A separable blur, across and then down, with any [`Kernel`]. `to` is like `from` unless it
    /// exists. `{to}_across` holds the half-way result.
    pub fn blur(&mut self, from: &str, to: &str, kernel: &Kernel) -> &mut Self {
        self.like(to, from);
        let across = format!("{to}_across");
        self.like(&across, to);
        let values = kernel.values();
        self.pass(
            Pass::new("blur across", SEPARABLE, "across", &across)
                .read("source", from)
                .values(&values),
        );
        self.pass(
            Pass::new("blur down", SEPARABLE, "down", to)
                .read("source", &across)
                .values(&values),
        )
    }

    /// Each pixel is the sum of the `side` × `side` pixels around it times `weights`, row by row
    /// from the top. `side` is odd.
    ///
    /// # Panics
    /// If there aren't `side` × `side` weights.
    #[allow(clippy::cast_precision_loss)] // A small side.
    pub fn convolve(&mut self, from: &str, to: &str, side: u32, weights: &[f32]) -> &mut Self {
        assert_eq!(weights.len(), (side * side) as usize, "side × side weights");
        self.like(to, from);
        let values: Vec<f32> = std::iter::once(side as f32)
            .chain(weights.iter().copied())
            .collect();
        self.pass(
            Pass::new("convolve", CONVOLVE, "convolve", to)
                .read("source", from)
                .values(&values),
        )
    }

    /// Half the size of `from`, with a filter of 13 taps.
    pub fn downsample(&mut self, from: &str, to: &str) -> &mut Self {
        let (size, format) = self.shape(from);
        self.sized(to, size.half(), format);
        self.pass(Pass::new("downsample", DOWNSAMPLE, "downsample", to).read("source", from))
    }

    /// `large` plus `weight` times `small` filtered by a tent of `radius` pixels of `small`.
    pub fn upsample(
        &mut self,
        small: &str,
        large: &str,
        to: &str,
        radius: f32,
        weight: f32,
    ) -> &mut Self {
        self.like(to, large);
        self.pass(
            Pass::new("upsample", UPSAMPLE, "upsample", to)
                .read("small", small)
                .read("large", large)
                .values(&[radius, weight]),
        )
    }

    /// A pyramid of `levels` targets `{name}1`, `{name}2`… each half the one before, from `from`.
    /// Gives their names.
    pub fn pyramid(&mut self, from: &str, name: &str, levels: u32) -> Vec<String> {
        let mut last = from.to_owned();
        (1..=levels)
            .map(|i| {
                let next = format!("{name}{i}");
                self.downsample(&last, &next);
                last.clone_from(&next);
                next
            })
            .collect()
    }

    /// A wide, cheap blur: halves `levels` times and doubles back, with the dual filter. `to` is
    /// like `from` unless it exists.
    pub fn dual_blur(&mut self, from: &str, to: &str, levels: u32) -> &mut Self {
        let (size, format) = self.shape(from);
        let mut sizes = vec![size];
        let mut last = from.to_owned();
        for i in 1..=levels {
            let next = format!("{to}_down{i}");
            sizes.push(size_after(&sizes, |s| s.half()));
            self.sized(&next, sizes[i as usize], format);
            self.pass(Pass::new("dual down", DUAL, "dual_down", &next).read("source", &last));
            last = next;
        }
        for i in (0..levels).rev() {
            let next = if i == 0 {
                self.like(to, from);
                to.to_owned()
            } else {
                let next = format!("{to}_up{i}");
                self.sized(&next, sizes[i as usize], format);
                next
            };
            self.pass(Pass::new("dual up", DUAL, "dual_up", &next).read("source", &last));
            last = next;
        }
        self
    }

    /// The Kawase blur: one pass for each offset, such as `[0, 1, 2, 2, 3]`, the first from
    /// `from` to `to` and the others on `to`.
    pub fn kawase(&mut self, from: &str, to: &str, offsets: &[f32]) -> &mut Self {
        self.like(to, from);
        for (i, offset) in offsets.iter().enumerate() {
            let source = if i == 0 { from } else { to };
            self.pass(
                Pass::new("kawase", KAWASE, "kawase", to)
                    .read("source", source)
                    .values(&[*offset]),
            );
        }
        self
    }

    /// Sobel: the strength of each edge in `to`'s first number, then the gradient across and down.
    pub fn edges(&mut self, from: &str, to: &str, of: Edges) -> &mut Self {
        let (size, _) = self.shape(from);
        self.sized(to, size, Format::Color);
        let mode = match of {
            Edges::Luma => 0.0,
            Edges::Value => 1.0,
            Edges::Relative => 2.0,
            Edges::Direction => 3.0,
        };
        self.pass(
            Pass::new("edges", EDGES, "sobel", to)
                .read("source", from)
                .values(&[mode]),
        )
    }

    /// The luma of each pixel, then its base-two logarithm.
    pub fn luminance(&mut self, from: &str, to: &str) -> &mut Self {
        let (size, _) = self.shape(from);
        self.sized(to, size, Format::Color);
        self.pass(Pass::new("luminance", LUMINANCE, "luminance", to).read("source", from))
    }

    /// Each pixel of `to`, which must exist, is the average, least, most or first of the pixels
    /// of `from` that it covers.
    pub fn reduce(&mut self, from: &str, to: &str, how: Reduce) -> &mut Self {
        let mode = how.mode();
        self.pass(
            Pass::new("reduce", REDUCE, "reduce", to)
                .read("source", from)
                .values(&[mode]),
        )
    }

    /// One pixel: the average luma of `from`, then the average of its logarithm. `exp2` of that is
    /// the average a camera's exposure wants.
    pub fn average_luminance(&mut self, from: &str, to: &str) -> &mut Self {
        let luma = format!("{to}_luma");
        self.luminance(from, &luma);
        let mut last = luma;
        for side in [64, 8] {
            let next = format!("{to}_{side}");
            self.sized(&next, Size::Fixed([side; 2]), Format::Color);
            self.reduce(&last, &next, Reduce::Average);
            last = next;
        }
        self.sized(to, Size::Fixed([1, 1]), Format::Color);
        self.reduce(&last, to, Reduce::Average)
    }

    /// The depth in metres, from [`DEPTH`].
    pub fn linear_depth(&mut self, to: &str) -> &mut Self {
        self.sized(to, Size::Frame(1), Format::Precise);
        self.pass(Pass::new("linear depth", DEPTHS, "linear", to).read("depth", DEPTH))
    }

    /// A pyramid of `levels` sizes in one target, each pixel the least, most or average linear
    /// depth of the four below it: what screen-space reflections and occlusion march through.
    /// Level 0 is the linear depth itself.
    pub fn depth_pyramid(&mut self, to: &str, levels: u32, how: Reduce) -> &mut Self {
        let mut target = Target::new(to, Size::Frame(1), Format::Precise);
        target.levels = levels.max(1);
        self.target(target);
        self.pass(Pass::new("linear depth", DEPTHS, "linear", to).read("depth", DEPTH));
        let mode = how.mode();
        for level in 1..levels {
            self.pass(
                Pass::new("depth pyramid", REDUCE, "reduce", to)
                    .read_from("source", to, Which::Level(level - 1))
                    .level(level)
                    .values(&[mode]),
            );
        }
        self
    }

    /// How far each pixel moved on the picture since the previous frame, in UV, from the
    /// camera's movement.
    pub fn motion(&mut self, to: &str) -> &mut Self {
        self.sized(to, Size::Frame(1), Format::Color);
        self.pass(Pass::new("motion", DEPTHS, "motion", to).read("depth", DEPTH))
    }

    /// A separable blur that stays on its side of an edge of `depth`, a linear depth. `sharpness`
    /// says how much a step of depth counts, relative to the depth.
    pub fn bilateral(
        &mut self,
        from: &str,
        depth: &str,
        to: &str,
        kernel: (u32, f32),
        sharpness: f32,
    ) -> &mut Self {
        self.like(to, from);
        let across = format!("{to}_across");
        self.like(&across, to);
        #[allow(clippy::cast_precision_loss)] // A small radius.
        let (radius, sigma) = (kernel.0 as f32, kernel.1);
        for (source, out, way) in [(from, &across[..], 0.0), (&across[..], to, 1.0)] {
            self.pass(
                Pass::new("bilateral", BILATERAL, "bilateral", out)
                    .read("source", source)
                    .read("depth", depth)
                    .values(&[radius, sigma, sharpness, way]),
            );
        }
        self
    }

    /// Doubles `small`, keeping edges of depth: `small_depth` is the linear depth at its size,
    /// `depth` at `to`'s, which must exist.
    pub fn bilateral_upsample(
        &mut self,
        small: &str,
        small_depth: &str,
        depth: &str,
        to: &str,
        sharpness: f32,
    ) -> &mut Self {
        self.pass(
            Pass::new("bilateral upsample", BILATERAL_UP, "bilateral_up", to)
                .read("small", small)
                .read("small_depth", small_depth)
                .read("depth", depth)
                .values(&[sharpness]),
        )
    }

    /// Mixes `current` into `to`, which keeps its history, where each pixel was in the previous
    /// frame by `motion`. `blend` is how much of this frame, and `clamp` keeps the history inside
    /// the colours around the pixel now.
    pub fn accumulate(
        &mut self,
        current: &str,
        motion: &str,
        to: &str,
        blend: f32,
        clamp: bool,
    ) -> &mut Self {
        let (size, format) = self.shape(current);
        let mut target = Target::new(to, size, format);
        target.history = true;
        self.target(target);
        self.pass(
            Pass::new("accumulate", ACCUMULATE, "accumulate", to)
                .read("current", current)
                .read_from("history", to, Which::Before)
                .read("motion", motion)
                .values(&[blend, if clamp { 1.0 } else { 0.0 }]),
        )
    }

    /// Looks each colour of `from` up in `lut`, a [`Size::Volume`] target, such as one made from
    /// [`identity_lut`].
    pub fn grade(&mut self, from: &str, lut: &str, to: &str) -> &mut Self {
        self.like(to, from);
        self.pass(
            Pass::new("grade", GRADE, "grade", to)
                .read("source", from)
                .read("lut", lut),
        )
    }
}

fn size_after(sizes: &[Size], next: impl Fn(Size) -> Size) -> Size {
    next(*sizes.last().expect("at least one"))
}
