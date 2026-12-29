//! Clustered forward lighting: the view is cut into [`TILES`] across the picture and [`SLICES`]
//! in depth, and a compute pass lists for each cluster the lamps that may reach into it, at most
//! [`CLUSTER_LIGHTS`]. A pixel reads only the lamps of its own cluster, and every parallel light.
//!
//! `cluster.wgsl` is the shader, and this the same in Rust: the tests prove that culling never
//! leaves out a lamp that reaches a point, here and on the graphics card. [`Clusters`] shows what
//! the graphics card lists, such as to check that a scene stays within the budget.

use crate::light::{Lamp, chosen};
use crate::view::{FAR, Matrix, NEAR};
use crate::{Gpu, Light, View};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;

/// Tiles across the picture and down it. A tile is a share of the picture, not a number of
/// pixels, so the grid is the same at any size.
pub const TILES: [u32; 2] = [16, 9];
/// Slices in depth, from the near plane to the far one, each deeper than the last by the same
/// ratio, so that clusters are about as deep as they are wide.
pub const SLICES: u32 = 24;
/// The clusters of a view.
pub const CLUSTERS: u32 = TILES[0] * TILES[1] * SLICES;
/// The most lamps one cluster lists. When more reach it, it keeps those nearest to the eye.
pub const CLUSTER_LIGHTS: u32 = 128;
/// How much larger a cluster's box is than the cluster, for its depth, so that a point that
/// rounding puts into a neighbour still finds its lamps.
const MARGIN: f32 = 1e-3;

/// Slices for each factor of e in depth.
#[allow(clippy::cast_precision_loss)] // A small number.
fn slice_scale() -> f32 {
    SLICES as f32 / (FAR / NEAR).ln()
}

/// The constants of `cluster.wgsl`, then the file.
pub(crate) fn wgsl() -> String {
    let [x, y] = TILES;
    format!(
        "const TILES_X: u32 = {x}u;\nconst TILES_Y: u32 = {y}u;\nconst SLICES: u32 = {SLICES}u;\n\
         const CLUSTERS: u32 = {CLUSTERS}u;\nconst CLUSTER_LIGHTS: u32 = {CLUSTER_LIGHTS}u;\n\
         const CLUSTER_NEAR: f32 = {NEAR:?};\nconst SLICE_SCALE: f32 = {:?};\n\
         const MARGIN: f32 = {MARGIN:?};\n{}",
        slice_scale(),
        include_str!("cluster.wgsl")
    )
}

/// The compute pass: one thread for each cluster.
const BIN: &str = "
@group(0) @binding(0) var<uniform> grid: Grid;
@group(0) @binding(1) var<storage, read> lights: array<Lamp>;
// How many lamps each cluster has, then the lamps of each, `CLUSTER_LIGHTS` apart.
@group(0) @binding(2) var<storage, read_write> clusters: array<u32>;

@compute @workgroup_size(64)
fn bin(@builtin(global_invocation_id) id: vec3u) {
    let c = id.x;
    if c >= CLUSTERS {
        return;
    }
    let b = cluster_bounds(grid, c);
    var n = 0u;
    // The lamps are nearest first, so a full cluster keeps the nearest.
    for (var i = grid.first; i < grid.count && n < CLUSTER_LIGHTS; i++) {
        if touches(grid, lights[i], b) {
            clusters[CLUSTERS + c * CLUSTER_LIGHTS + n] = i;
            n++;
        }
    }
    clusters[c] = n;
}
";

/// How a view is cut, for the shader. 96 bytes, as `Grid` in `cluster.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Grid {
    pub eye_from_world: Matrix,
    /// Half the width and height of the picture at a depth of one metre.
    pub half: [f32; 2],
    /// The parallel lights come first, then the lamps up to `count`.
    pub first: u32,
    pub count: u32,
    /// 0 when every pixel reads every lamp, such as for the faces of a cube.
    pub culled: u32,
    pub pad: u32,
    /// How far the outer clusters reach past the sides of the picture, at a depth of one metre.
    pub edge: [f32; 2],
}

impl Grid {
    pub fn new(view: &View, aspect: f32, first: usize, count: usize, culled: bool) -> Self {
        let small = |n: usize| u32::try_from(n).expect("at most LIGHTS");
        Self {
            eye_from_world: view.eye_matrix(),
            half: view.frame(aspect).1,
            first: small(first),
            count: small(count),
            culled: u32::from(culled),
            pad: 0,
            edge: [0.0; 2],
        }
    }

    /// The grid of a picture of `size` pixels whose camera moves inside a pixel each frame. A
    /// pixel at a side can then show a point half a pixel outside the picture, which
    /// [`cluster_of`](Self::cluster_of) puts into the outer cluster, so that one reaches as far.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
    pub fn jittered(self, [width, height]: [u32; 2]) -> Self {
        // A pixel is `2 * half / width` wide at one metre, and the jitter moves it at most half.
        Self {
            edge: [
                self.half[0] / width.max(1) as f32,
                self.half[1] / height.max(1) as f32,
            ],
            ..self
        }
    }

    fn eye(&self, p: Vec3, w: f32) -> Vec3 {
        let m = &self.eye_from_world;
        let row = |r: usize| m[0][r] * p.x + m[1][r] * p.y + m[2][r] * p.z + m[3][r] * w;
        Vec3::new(row(0), row(1), row(2))
    }

    /// As `cluster_of` in the shader.
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    #[allow(clippy::cast_sign_loss)] // Clamped to the grid first.
    pub fn cluster_of(&self, world: Vec3) -> u32 {
        let p = self.eye(world, 1.0);
        let depth = (-p.z).max(NEAR);
        let tile = |x: f32, half: f32, tiles: u32| {
            let across = x / (depth * half) * 0.5 + 0.5;
            (across * tiles as f32)
                .floor()
                .clamp(0.0, (tiles - 1) as f32) as u32
        };
        let x = tile(p.x, self.half[0], TILES[0]);
        let y = tile(p.y, self.half[1], TILES[1]);
        let slice = ((depth / NEAR).ln() * slice_scale())
            .floor()
            .clamp(0.0, (SLICES - 1) as f32) as u32;
        x + TILES[0] * (y + TILES[1] * slice)
    }

    /// As `cluster_bounds` in the shader: the low and high corners in the eye's space.
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    pub fn bounds(&self, c: u32) -> (Vec3, Vec3) {
        let (x, y, z) = (
            c % TILES[0],
            (c / TILES[0]) % TILES[1],
            c / (TILES[0] * TILES[1]),
        );
        let near = NEAR * (z as f32 / slice_scale()).exp();
        let far = NEAR * ((z + 1) as f32 / slice_scale()).exp();
        let edge = |i: u32, tiles: u32, half: f32| (i as f32 / tiles as f32 * 2.0 - 1.0) * half;
        let span = |i: u32, tiles: u32, half: f32, outer: f32| {
            let (low, high) = (edge(i, tiles, half), edge(i + 1, tiles, half));
            let (low, high) = ((low * near).min(low * far), (high * near).max(high * far));
            let grow = |side: bool| if side { outer * far } else { 0.0 };
            (low - grow(i == 0), high + grow(i == tiles - 1))
        };
        let (x0, x1) = span(x, TILES[0], self.half[0], self.edge[0]);
        let (y0, y1) = span(y, TILES[1], self.half[1], self.edge[1]);
        let margin = Vec3::new(1.0, 1.0, 1.0) * (MARGIN * far);
        (
            Vec3::new(x0, y0, -far) - margin,
            Vec3::new(x1, y1, -near) + margin,
        )
    }

    /// As `touches` in the shader.
    pub fn touches(&self, l: &Lamp, (low, high): (Vec3, Vec3)) -> bool {
        let at = self.eye(Vec3::new(l.at[0], l.at[1], l.at[2]), 1.0);
        let positive = |v: Vec3| Vec3::new(v.x.max(0.0), v.y.max(0.0), v.z.max(0.0));
        let outside = positive(low - at) + positive(at - high);
        if outside.dot(outside) > l.reach * l.reach {
            return false;
        }
        if l.cos_outer <= 0.0 {
            return true;
        }
        let axis = self.eye(Vec3::new(l.toward[0], l.toward[1], l.toward[2]), 0.0);
        let middle = (low + high) * 0.5;
        let radius = (high - low).length() * 0.5;
        let v = middle - at;
        let along = v.dot(axis);
        let across = (v.dot(v) - along * along).max(0.0).sqrt();
        let beyond = l.cos_outer * across - l.sin_outer * along;
        beyond <= radius && along >= -radius
    }
}

/// What the compute pass lists for a view, worked out here: which lights a pixel reads.
pub struct Clusters {
    grid: Grid,
    /// The index in the lights given of each lamp of the frame.
    given: Vec<usize>,
    /// The lamps of each cluster, as indices into the frame's lamps.
    pub(crate) lists: Vec<Vec<u32>>,
    /// How many lamps reach each cluster, also beyond the budget.
    reach: Vec<usize>,
}

impl Clusters {
    /// The clusters of `view` in a picture `aspect` times wider than high, lit by `lights`, as
    /// [`Renderer::set_lights`](crate::Renderer::set_lights) takes them.
    #[must_use]
    pub fn new(view: &View, aspect: f32, lights: &[Light]) -> Self {
        Self::listed(view, aspect, lights, |grid| grid)
    }

    /// As [`new`](Self::new), for a picture of `size` pixels whose camera moves inside a pixel
    /// each frame, as with [`Passes::jitter`](crate::post::Passes::jitter).
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
    pub fn jittered(view: &View, size: [u32; 2], lights: &[Light]) -> Self {
        let aspect = size[0] as f32 / size[1].max(1) as f32;
        Self::listed(view, aspect, lights, |grid| grid.jittered(size))
    }

    fn listed(view: &View, aspect: f32, lights: &[Light], grid: impl Fn(Grid) -> Grid) -> Self {
        let (given, first) = chosen(lights, view.eye);
        let lamps: Vec<Lamp> = given.iter().map(|&i| Lamp::new(&lights[i])).collect();
        let grid = grid(Grid::new(view, aspect, first, lamps.len(), true));
        let mut lists = Vec::with_capacity(CLUSTERS as usize);
        let mut reach = Vec::with_capacity(CLUSTERS as usize);
        for c in 0..CLUSTERS {
            let bounds = grid.bounds(c);
            let all: Vec<u32> = (grid.first..grid.count)
                .filter(|&i| grid.touches(&lamps[i as usize], bounds))
                .collect();
            reach.push(all.len());
            lists.push(all.into_iter().take(CLUSTER_LIGHTS as usize).collect());
        }
        Self {
            grid,
            given,
            lists,
            reach,
        }
    }

    /// The lights that a pixel showing `point` reads, as indices into the lights given: every
    /// parallel light, then the lamps of its cluster.
    #[must_use]
    pub fn at(&self, point: Vec3) -> Vec<usize> {
        let first = self.grid.first as usize;
        let list = &self.lists[self.grid.cluster_of(point) as usize];
        let lamps = list.iter().map(|&i| self.given[i as usize]);
        self.given[..first].iter().copied().chain(lamps).collect()
    }

    /// The most lamps that reach one cluster. Above [`CLUSTER_LIGHTS`], the farthest are left out.
    #[must_use]
    pub fn most(&self) -> usize {
        self.reach.iter().copied().max().unwrap_or(0)
    }

    /// How many lamps a cluster lists on average, of those that list any.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    pub fn mean(&self) -> f64 {
        let some: Vec<usize> = self.lists.iter().map(Vec::len).filter(|&n| n > 0).collect();
        some.iter().sum::<usize>() as f64 / some.len().max(1) as f64
    }
}

/// The lamps of a frame on the graphics card, and the compute pass that bins them.
pub(crate) struct Binner {
    pipeline: wgpu::ComputePipeline,
    grid: wgpu::Buffer,
    /// [`LIGHTS`](crate::LIGHTS) of them, for every pass of a frame.
    pub lights: wgpu::Buffer,
    /// How many lamps each cluster has, then the lamps of each.
    pub clusters: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl Binner {
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cluster.wgsl"),
            source: wgpu::ShaderSource::Wgsl((wgsl() + BIN).into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("clusters"),
            layout: None,
            module: &module,
            entry_point: Some("bin"),
            compilation_options: Default::default(),
            cache: None,
        });
        let buffer = |label, size: usize, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let storage = wgpu::BufferUsages::STORAGE;
        let grid = buffer("grid", size_of::<Grid>(), wgpu::BufferUsages::UNIFORM);
        let lights = buffer("lights", crate::LIGHTS * size_of::<Lamp>(), storage);
        let words = (CLUSTERS * (1 + CLUSTER_LIGHTS)) as usize;
        let clusters = buffer(
            "clusters",
            words * 4,
            storage | wgpu::BufferUsages::COPY_SRC,
        );
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("clusters"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: grid.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: clusters.as_entire_binding(),
                },
            ],
        });
        Self {
            pipeline,
            grid,
            lights,
            clusters,
            group,
        }
    }

    /// Sends the lamps of a frame, at most [`LIGHTS`](crate::LIGHTS).
    pub fn write(&self, gpu: &Gpu, lamps: &[Lamp]) {
        if !lamps.is_empty() {
            gpu.queue
                .write_buffer(&self.lights, 0, bytemuck::cast_slice(lamps));
        }
    }

    /// Lists the lamps of each cluster of `grid`, before the passes that read them.
    pub fn bin(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        grid: &Grid,
        timestamp_writes: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        gpu.queue
            .write_buffer(&self.grid, 0, bytemuck::bytes_of(grid));
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("clusters"),
            timestamp_writes,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group, &[]);
        pass.dispatch_workgroups(CLUSTERS.div_ceil(64), 1, 1);
    }
}

#[cfg(test)]
mod tests;
