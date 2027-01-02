//! Figures whose joints move their vertices. The mesh goes to the graphics card once, and stays
//! there while frames use it. Each frame sends only the matrices of the joints and the weights of
//! the morph targets, and a compute pass moves the vertices by them before anything draws. The
//! processor then never touches a moved vertex.

use crate::mesh::{Paint, Point};
use crate::renderer::{Source, over, write};
use crate::{Figure, Gpu};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::collections::BTreeMap;
use std::sync::Arc;
use wgpu::BufferUsages;

/// What moves the vertices of a [`Figure`] on the graphics card. The figure's positions and
/// normals are then those of its mesh before the joints move it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Skin {
    /// Four joints for each vertex, as indices into [`Skin::matrices`], and their weights. Empty
    /// moves every vertex by the first matrix alone, as a part that hangs from one node.
    pub joints: Arc<[[u16; 4]]>,
    pub weights: Arc<[[f32; 4]]>,
    /// The matrix of each joint, by columns: from the figure's positions to its own space. Share
    /// the mesh's `Arc`s from frame to frame and send only these anew.
    pub matrices: Arc<[[f32; 16]]>,
    /// What moves the vertices before the joints do. Share its targets from frame to frame too.
    pub morphs: Option<Morphs>,
}

/// The morph targets of a [`Figure`], and how much of each it shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Morphs {
    pub targets: Arc<[MorphTarget]>,
    /// One for each target. A missing one is 0.
    pub weights: Arc<[f32]>,
    /// Whether each three vertices are a triangle of their own with the normal of its face. A
    /// morphed one then takes the normal of its morphed face.
    pub flat: bool,
}

/// What a morph target adds to each vertex, times its weight.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MorphTarget {
    /// One for each vertex.
    pub positions: Vec<Vec3>,
    /// One for each vertex, or empty if the target leaves the normals alone.
    pub normals: Vec<Vec3>,
}

impl MorphTarget {
    /// The farthest that it moves a vertex with a weight of 1.
    fn reach(&self) -> f32 {
        self.positions
            .iter()
            .map(|p| p.length())
            .fold(0.0, f32::max)
    }
}

impl Morphs {
    /// Each target that adds something, with its weight.
    fn used(&self) -> impl Iterator<Item = (usize, f32)> {
        let weights = self.weights.iter().copied().take(self.targets.len());
        weights.enumerate().filter(|&(_, w)| w != 0.0)
    }

    /// The positions and normals of `figure` with the targets added, or `None` if none adds
    /// anything. A normal stays as it is where adding makes it nothing.
    fn added(&self, figure: &Figure) -> Option<(Vec<Vec3>, Vec<Vec3>)> {
        self.used().next()?;
        let mut positions = figure.positions.to_vec();
        let mut normals = figure.normals.to_vec();
        for (t, w) in self.used() {
            let target = &self.targets[t];
            for (p, d) in positions.iter_mut().zip(&target.positions) {
                *p += *d * w;
            }
            for (n, d) in normals.iter_mut().zip(&target.normals) {
                *n += *d * w;
            }
        }
        if self.flat {
            let faces = positions.as_chunks::<3>().0.iter();
            for (p, n) in faces.zip(normals.as_chunks_mut::<3>().0) {
                n.fill(
                    (p[1] - p[0])
                        .cross(p[2] - p[0])
                        .normalized()
                        .unwrap_or(Vec3::Y),
                );
            }
        }
        for (n, &rest) in normals.iter_mut().zip(figure.normals.iter()) {
            *n = n.normalized().unwrap_or(rest);
        }
        Some((positions, normals))
    }
}

impl Skin {
    /// The matrix that moves vertex `v`: those of its joints mixed by their weights.
    fn of(&self, v: usize) -> [f32; 16] {
        let Some((joints, weights)) = self.joints.get(v).zip(self.weights.get(v)) else {
            return self.matrices.first().copied().unwrap_or(IDENTITY);
        };
        let mut m = [0.0; 16];
        for (&j, &w) in joints.iter().zip(weights) {
            let joint = self.matrices.get(usize::from(j)).unwrap_or(&IDENTITY);
            for (m, j) in m.iter_mut().zip(joint) {
                *m += j * w;
            }
        }
        m
    }
}

const IDENTITY: [f32; 16] = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

fn point(m: &[f32; 16], p: Vec3) -> Vec3 {
    Vec3::new(
        m[0] * p.x + m[4] * p.y + m[8] * p.z + m[12],
        m[1] * p.x + m[5] * p.y + m[9] * p.z + m[13],
        m[2] * p.x + m[6] * p.y + m[10] * p.z + m[14],
    )
}

/// By the cofactors, so that the normal stays square to the surface under a scale that differs
/// by axis, as `kepler-anim` moves it. Not length one.
fn normal(m: &[f32; 16], n: Vec3) -> Vec3 {
    let (a, b, c) = (
        Vec3::new(m[0], m[1], m[2]),
        Vec3::new(m[4], m[5], m[6]),
        Vec3::new(m[8], m[9], m[10]),
    );
    let (bc, ca, ab) = (b.cross(c), c.cross(a), a.cross(b));
    let moved = bc * n.x + ca * n.y + ab * n.z;
    if a.dot(bc) < 0.0 { -moved } else { moved }
}

/// How much longer `m` makes a vector at most: the sum of the lengths of its columns, which is
/// never less than its largest stretch.
fn stretch(m: &[f32; 16]) -> f32 {
    (0..3)
        .map(|c| Vec3::new(m[4 * c], m[4 * c + 1], m[4 * c + 2]).length())
        .sum()
}

impl Figure {
    /// The figure with its vertices where its [`Skin`] puts them, moved on the processor, and
    /// without the skin. For a test, or a picture made where no graphics card can compute. The
    /// graphics card gives the same within the rounding of its arithmetic.
    #[must_use]
    pub fn skinned(&self) -> Figure {
        let Some(skin) = &self.skin else {
            return self.clone();
        };
        let morphed = skin.morphs.as_ref().and_then(|m| m.added(self));
        let (rest, rest_normals) = match &morphed {
            Some((p, n)) => (p.as_slice(), n.as_slice()),
            None => (&self.positions[..], &self.normals[..]),
        };
        let (positions, normals) = (0..rest.len())
            .map(|v| {
                let m = skin.of(v);
                let (p, n) = (rest[v], rest_normals[v]);
                (point(&m, p), normal(&m, n).normalized().unwrap_or(n))
            })
            .unzip::<_, _, Vec<_>, Vec<_>>();
        Figure {
            positions: positions.into(),
            normals: normals.into(),
            skin: None,
            ..self.clone()
        }
    }

    /// The middle of a sphere in its own space that holds each vertex wherever its skin puts it,
    /// and its radius.
    pub(crate) fn own_sphere(&self) -> (Option<Vec3>, f32) {
        let rest = crate::sphere(&self.positions);
        let Some(skin) = &self.skin else {
            return rest;
        };
        let targets = skin.morphs.iter().flat_map(|m| m.targets.iter());
        skin.sphere(rest, &targets.map(MorphTarget::reach).collect::<Vec<_>>())
    }
}

impl Skin {
    /// A sphere around every vertex in this pose, from that around the mesh at rest and how far
    /// each morph target reaches. Each joint moves the sphere around the mesh somewhere, and a
    /// vertex is a mix of where its joints move it: so the sphere around all those spheres holds it.
    fn sphere(
        &self,
        (middle, mut radius): (Option<Vec3>, f32),
        reaches: &[f32],
    ) -> (Option<Vec3>, f32) {
        let Some(middle) = middle else {
            return (None, radius);
        };
        for (t, w) in self.morphs.iter().flat_map(Morphs::used) {
            radius += reaches[t] * w.abs();
        }
        let moved: Vec<(Vec3, f32)> = self
            .matrices
            .iter()
            .map(|m| (point(m, middle), radius * stretch(m)))
            .collect();
        let Some(&(first, _)) = moved.first() else {
            return (Some(middle), radius);
        };
        let (low, high) = moved.iter().fold((first, first), |(l, h), &(p, r)| {
            (
                Vec3::new(l.x.min(p.x - r), l.y.min(p.y - r), l.z.min(p.z - r)),
                Vec3::new(h.x.max(p.x + r), h.y.max(p.y + r), h.z.max(p.z + r)),
            )
        });
        let around = (low + high) * 0.5;
        let reach = moved
            .iter()
            .map(|&(p, r)| (p - around).length() + r)
            .fold(0.0, f32::max);
        (Some(around), reach)
    }
}

/// A vertex of a mesh on the card, as `Rest` in `skin.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Rest {
    point: Point,
    /// Four joints of 16 bits, two in each.
    joints: [u32; 2],
    weights: [f32; 4],
}

/// What one dispatch moves: figures that share a mesh. As `Job` in `skin.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
struct Job {
    vertices: u32,
    targets: u32,
    flat: u32,
    joints: u32,
    first: u32,
    stride: u32,
    at: u32,
    total: u32,
}

const REST: u64 = size_of::<Rest>() as u64;
const POINT: u64 = size_of::<Point>() as u64;
const COLUMN: u64 = size_of::<[f32; 4]>() as u64;
const SHADER: &str = include_str!("skin.wgsl");
const GROUP: u32 = 64;
/// The most workgroups on one axis that every graphics card dispatches.
const ROW: u32 = 65_535;
/// A mesh whose `Arc`s somebody still holds leaves the card after this many frames without it: one
/// that only some views see isn't sent again each time.
const KEPT: u64 = 60;

/// What tells a mesh from others: where each of its parts is in memory, and how long it is. The
/// empty ones are all alike. In the order of [`key`].
type Key = [(usize, usize); 9];

fn key(figure: &Figure, skin: &Skin) -> Key {
    fn of<T>(a: &[T]) -> (usize, usize) {
        if a.is_empty() {
            return (0, 0);
        }
        (a.as_ptr() as usize, a.len())
    }
    [
        of(&figure.positions),
        of(&figure.normals),
        of(&figure.indices),
        of(&figure.uvs),
        of(&figure.uvs1),
        of(&figure.colors),
        of(&skin.joints),
        of(&skin.weights),
        skin.morphs.as_ref().map_or((0, 0), |m| of(&m.targets)),
    ]
}

/// Whether somebody still holds a part of a mesh. The `Weak` inside keeps its address from being
/// used for another one.
type Held = Box<dyn Fn() -> bool + Send + Sync>;

fn held<T: Send + Sync + 'static>(part: &Arc<[T]>) -> Option<Held> {
    let weak = Arc::downgrade(part);
    (!part.is_empty()).then(|| Box::new(move || weak.strong_count() > 0) as Held)
}

/// The bytes of a mesh at rest, of what its targets add and of its moved vertices. In `u64`, as the
/// product of the counts can be more than a `usize` in the browser, and a wrapped one would fit.
fn sizes(vertices: u64, targets: u64) -> [u64; 3] {
    let moved = vertices.saturating_mul(POINT);
    [
        vertices.saturating_mul(REST),
        moved.saturating_mul(targets),
        moved,
    ]
}

/// A skinned mesh on the graphics card.
struct Card {
    vertices: u32,
    targets: u32,
    rest: wgpu::Buffer,
    /// What the morph targets add, one after the other.
    added: Option<wgpu::Buffer>,
    paint: wgpu::Buffer,
    indices: wgpu::Buffer,
    /// Around the mesh at rest, and how far each target moves a vertex.
    sphere: (Option<Vec3>, f32),
    reaches: Vec<f32>,
    held: Vec<Held>,
    /// The last frame that used it.
    used: u64,
}

impl Card {
    /// `None` without anything to draw.
    ///
    /// # Errors
    /// If a part of it is more than a buffer of the card holds.
    fn new(gpu: &Gpu, figure: &Figure, skin: &Skin) -> Result<Option<Self>, String> {
        let count = figure.positions.len();
        if count == 0 || figure.indices.is_empty() {
            return Ok(None);
        }
        let targets = skin.morphs.as_ref().map_or(&[][..], |m| &m.targets);
        let most = gpu.most_bound();
        for bytes in sizes(count as u64, targets.len() as u64) {
            over("a skinned mesh", bytes, most)?;
        }
        over(
            "the indices of a mesh",
            size_of_val(&figure.indices[..]) as u64,
            gpu.most_bytes(),
        )?;
        let pack = |j: [u16; 4]| {
            let j = j.map(u32::from);
            [j[0] | j[1] << 16, j[2] | j[3] << 16]
        };
        let rest: Vec<Rest> = (figure.positions.iter().zip(figure.normals.iter()))
            .enumerate()
            .map(|(v, (&p, &n))| {
                let (joints, weights) = match skin.joints.get(v).zip(skin.weights.get(v)) {
                    Some((&j, &w)) => (pack(j), w),
                    None => ([0; 2], [1.0, 0.0, 0.0, 0.0]),
                };
                Rest {
                    point: Point::new(p, n),
                    joints,
                    weights,
                }
            })
            .collect();
        let paint: Vec<Paint> = (0..count).map(|v| Paint::of(figure, v)).collect();
        let added: Vec<Point> = targets
            .iter()
            .flat_map(|t| {
                let of = |from: &[Vec3], v: usize| from.get(v).copied().unwrap_or(Vec3::ZERO);
                (0..count).map(move |v| Point::new(of(&t.positions, v), of(&t.normals, v)))
            })
            .collect();
        let buffer = |contents, usage| {
            use wgpu::util::DeviceExt;
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("skinned mesh"),
                    contents,
                    usage,
                })
        };
        Ok(Some(Self {
            vertices: u32::try_from(count).expect("fewer vertices than a buffer holds"),
            targets: u32::try_from(targets.len()).expect("fewer targets than a buffer holds"),
            rest: buffer(bytemuck::cast_slice(&rest), BufferUsages::STORAGE),
            added: (!added.is_empty())
                .then(|| buffer(bytemuck::cast_slice(&added), BufferUsages::STORAGE)),
            paint: buffer(bytemuck::cast_slice(&paint), BufferUsages::VERTEX),
            indices: buffer(bytemuck::cast_slice(&figure.indices), BufferUsages::INDEX),
            sphere: crate::sphere(&figure.positions),
            reaches: targets.iter().map(MorphTarget::reach).collect(),
            held: [
                held(&figure.positions),
                held(&figure.normals),
                held(&figure.indices),
                held(&figure.uvs),
                held(&figure.uvs1),
                held(&figure.colors),
                held(&skin.joints),
                held(&skin.weights),
                skin.morphs.as_ref().and_then(|m| held(&m.targets)),
            ]
            .into_iter()
            .flatten()
            .collect(),
            used: 0,
        }))
    }
}

/// How many of `left` figures go into the last page of each of two lists of pages, which grow if
/// not even one does: `used` bytes of each are taken, and a figure takes `each`, never more than
/// the `most` bytes of a page.
fn room(used: [&mut Vec<u64>; 2], each: [u64; 2], most: u64, left: usize) -> usize {
    let mut fits = left as u64;
    for (used, each) in used.into_iter().zip(each) {
        if used.last().is_none_or(|u| u + each > most) {
            used.push(0);
        }
        fits = fits.min((most - used[used.len() - 1]) / each);
    }
    usize::try_from(fits).expect("at most `left`")
}

/// The skinned meshes on the card, and the compute pass that moves their vertices.
pub(crate) struct Skinner {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    meshes: BTreeMap<Key, Card>,
    frame: u64,
    /// The moved vertices of a frame, in as many buffers as the limits of the card ask for, and
    /// the poses that move them.
    points: Vec<wgpu::Buffer>,
    poses: Vec<wgpu::Buffer>,
    jobs: wgpu::Buffer,
    /// For a mesh without morph targets.
    nothing: wgpu::Buffer,
    /// Meshes sent so far.
    #[cfg(test)]
    sent: usize,
}

impl Skinner {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let entry = |binding, ty, has_dynamic_offset, size| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty,
                has_dynamic_offset,
                min_binding_size: size,
            },
            count: None,
        };
        // Four, which every device allows in a stage.
        let storage = |binding, read_only| {
            let ty = wgpu::BufferBindingType::Storage { read_only };
            entry(binding, ty, false, None)
        };
        let job = wgpu::BufferSize::new(size_of::<Job>() as u64);
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin"),
            entries: &[
                storage(0, false),
                storage(1, true),
                storage(2, true),
                storage(3, true),
                entry(4, wgpu::BufferBindingType::Uniform, true, job),
            ],
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin.wgsl"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skin"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skin"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            pipeline,
            layout,
            meshes: BTreeMap::new(),
            frame: 0,
            points: vec![],
            poses: vec![],
            jobs: crate::renderer::buffer(device, 1 << 12, BufferUsages::UNIFORM),
            nothing: crate::renderer::buffer(device, 1 << 5, BufferUsages::STORAGE),
            #[cfg(test)]
            sent: 0,
        }
    }

    /// Starts a frame: frees the meshes that nobody holds any more, or that no frame used for a
    /// while.
    pub(crate) fn start(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.meshes
            .retain(|_, c| frame - c.used <= KEPT && c.held.iter().all(|held| held()));
    }

    /// The sphere of [`Figure::own_sphere`]. Sends the mesh of a figure with a skin to the card if
    /// it isn't there, and then never reads its vertices again. One that the card can't hold stays
    /// out, and [`Skinner::run`] says so.
    pub(crate) fn sphere(&mut self, gpu: &Gpu, figure: &Figure) -> (Option<Vec3>, f32) {
        let Some(skin) = &figure.skin else {
            return figure.own_sphere();
        };
        let key = key(figure, skin);
        if !self.meshes.contains_key(&key)
            && let Ok(Some(card)) = Card::new(gpu, figure, skin)
        {
            self.meshes.insert(key, card);
            #[cfg(test)]
            {
                self.sent += 1;
            }
        }
        match self.meshes.get_mut(&key) {
            Some(card) => {
                card.used = self.frame;
                skin.sphere(card.sphere, &card.reaches)
            }
            None => figure.own_sphere(),
        }
    }

    /// Moves the vertices of `figures`, before what the queue gets next, and says where each is:
    /// `None` for one with nothing to draw. [`Skinner::sphere`] has seen each in this frame.
    ///
    /// # Errors
    /// For each figure that the card can't hold.
    pub(crate) fn run(
        &mut self,
        gpu: &Gpu,
        figures: &[&Figure],
    ) -> Vec<Result<Option<Source>, String>> {
        let most = gpu.most_bound();
        let mut out: Vec<Result<Option<Source>, String>> =
            figures.iter().map(|_| Ok(None)).collect();
        // Those with the same mesh go together.
        let mut alike: BTreeMap<(Key, usize, bool), Vec<usize>> = BTreeMap::new();
        for (i, figure) in figures.iter().enumerate() {
            let Some(skin) = &figure.skin else { continue };
            let key = key(figure, skin);
            if self.meshes.contains_key(&key) {
                let flat = skin.morphs.as_ref().is_some_and(|m| m.flat);
                alike
                    .entry((key, skin.matrices.len().max(1), flat))
                    .or_default()
                    .push(i);
            } else if let Err(why) = Card::new(gpu, figure, skin) {
                out[i] = Err(why);
            }
        }
        let count = |n: u64| u32::try_from(n).expect("less than a buffer holds");
        let mut points: Vec<u64> = vec![];
        let mut taken: Vec<u64> = vec![];
        let mut poses: Vec<Vec<[f32; 4]>> = vec![];
        let mut jobs: Vec<(Job, Key, usize, usize)> = vec![];
        // Where each figure is: its page and its first byte.
        let mut places: Vec<(usize, usize, u64, Key)> = vec![];
        for ((key, joints, flat), members) in alike {
            let card = &self.meshes[&key];
            let size = u64::from(card.vertices) * POINT;
            let stride = joints as u64 * 4 + u64::from(card.targets).div_ceil(4);
            if let Err(why) = over("the pose of a figure", stride * COLUMN, most) {
                for i in members {
                    out[i] = Err(why.clone());
                }
                continue;
            }
            let mut left = &members[..];
            while !left.is_empty() {
                let each = [size, stride * COLUMN];
                let fits = room([&mut points, &mut taken], each, most, left.len());
                poses.resize(taken.len(), vec![]);
                let (now, later) = left.split_at(fits);
                left = later;
                let (page, pose) = (points.len() - 1, taken.len() - 1);
                jobs.push((
                    Job {
                        vertices: card.vertices,
                        targets: card.targets,
                        flat: u32::from(flat),
                        joints: count(joints as u64),
                        first: count(poses[pose].len() as u64),
                        stride: count(stride),
                        at: count(points[page] / POINT),
                        total: count(u64::from(card.vertices) * fits as u64),
                    },
                    key,
                    page,
                    pose,
                ));
                for &i in now {
                    places.push((i, page, points[page], key));
                    points[page] += size;
                    let skin = figures[i].skin.as_ref().expect("only those with one");
                    let to = &mut poses[pose];
                    if skin.matrices.is_empty() {
                        to.extend_from_slice(bytemuck::cast_slice(&IDENTITY));
                    }
                    to.extend_from_slice(bytemuck::cast_slice(&skin.matrices));
                    let weights = skin.morphs.as_ref().map_or(&[][..], |m| &m.weights);
                    to.extend((0..card.targets as usize).step_by(4).map(|t| {
                        std::array::from_fn(|k| weights.get(t + k).copied().unwrap_or(0.0))
                    }));
                }
                taken[pose] += fits as u64 * stride * COLUMN;
            }
        }
        if jobs.is_empty() {
            return out;
        }
        self.dispatch(gpu, &points, &poses, &jobs);
        for (i, page, at, key) in places {
            let card = &self.meshes[&key];
            out[i] = Ok(Some(Source {
                points: (self.points[page].clone(), at),
                paint: card.paint.clone(),
                indices: card.indices.clone(),
            }));
        }
        out
    }

    /// Runs `jobs`, each with its mesh and the pages of its points and its poses. `points` are the
    /// bytes that each page needs.
    fn dispatch(
        &mut self,
        gpu: &Gpu,
        points: &[u64],
        poses: &[Vec<[f32; 4]>],
        jobs: &[(Job, Key, usize, usize)],
    ) {
        let device = &gpu.device;
        for (i, &bytes) in points.iter().enumerate() {
            if self.points.get(i).is_none_or(|b| b.size() < bytes) {
                let size = bytes.next_power_of_two().min(gpu.most_bound());
                let usage = BufferUsages::STORAGE | BufferUsages::VERTEX;
                let size = usize::try_from(size).expect("a buffer fits the memory");
                let page = crate::renderer::buffer(device, size, usage);
                self.points.truncate(i);
                self.points.push(page);
            }
        }
        for (i, poses) in poses.iter().enumerate() {
            if self.poses.len() == i {
                let page = crate::renderer::buffer(device, 1 << 12, BufferUsages::STORAGE);
                self.poses.push(page);
            }
            let bytes = bytemuck::cast_slice(poses);
            write(gpu, &mut self.poses[i], bytes, BufferUsages::STORAGE);
        }
        // Each job starts where a uniform may start.
        let align = device.limits().min_uniform_buffer_offset_alignment as usize;
        let step = size_of::<Job>().next_multiple_of(align);
        let mut bytes = vec![0; jobs.len() * step];
        for ((job, ..), to) in jobs.iter().zip(bytes.chunks_mut(step)) {
            to[..size_of::<Job>()].copy_from_slice(bytemuck::bytes_of(job));
        }
        write(gpu, &mut self.jobs, &bytes, BufferUsages::UNIFORM);
        fn bound(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("skin"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            for (i, (job, key, page, pose)) in jobs.iter().enumerate() {
                let card = &self.meshes[key];
                let entries = [
                    bound(0, &self.points[*page]),
                    bound(1, &card.rest),
                    bound(2, &self.poses[*pose]),
                    bound(3, card.added.as_ref().unwrap_or(&self.nothing)),
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.jobs,
                            offset: 0,
                            size: wgpu::BufferSize::new(size_of::<Job>() as u64),
                        }),
                    },
                ];
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("skin"),
                    layout: &self.layout,
                    entries: &entries,
                });
                let offset = u32::try_from(i * step).expect("fewer meshes than memory holds");
                pass.set_bind_group(0, &group, &[offset]);
                let groups = job.total.div_ceil(GROUP);
                pass.dispatch_workgroups(groups.min(ROW), groups.div_ceil(ROW), 1);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// Meshes on the card, meshes sent so far, and buffers of moved vertices.
    #[cfg(test)]
    pub(crate) fn counts(&self) -> (usize, usize, usize) {
        (self.meshes.len(), self.sent, self.points.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Canvas, Gpu, Renderer, View};
    use kepler_math::{Quat, Transform};

    /// Joint 1 turns by `angle` around the Z axis through (0, 1, 0) and stretches X by `wide`.
    fn bend(angle: f32, wide: f32) -> [f32; 16] {
        let (s, c) = (angle.sin(), angle.cos());
        [
            c * wide,
            s * wide,
            0.0,
            0.0, //
            -s,
            c,
            0.0,
            0.0, //
            0.0,
            0.0,
            1.0,
            0.0, //
            s,
            1.0 - c,
            0.0,
            1.0,
        ]
    }

    /// A bar of two squares from Y 0 to 2, facing -Z: the lower row on joint 0, the middle half on
    /// each, the upper row on joint 1.
    fn bar(angle: f32) -> Figure {
        let rows = [0.0, 1.0, 2.0];
        let positions: Vec<Vec3> = rows
            .iter()
            .flat_map(|&y| [Vec3::new(-0.3, y, 0.0), Vec3::new(0.3, y, 0.0)])
            .collect();
        let weights = [
            [1.0, 0.0, 0.0, 0.0],
            [0.5, 0.5, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
        ];
        Figure {
            at: Transform {
                position: Vec3::new(0.0, -1.0, 3.0),
                rotation: Quat::IDENTITY,
            },
            normals: vec![-Vec3::Z; positions.len()].into(),
            positions: positions.into(),
            indices: vec![0, 2, 1, 1, 2, 3, 2, 4, 3, 3, 4, 5].into(),
            color: [220, 120, 60],
            double_sided: true,
            skin: Some(Skin {
                joints: vec![[0, 1, 0, 0]; 6].into(),
                weights: weights.iter().flat_map(|&w| [w, w]).collect(),
                matrices: vec![IDENTITY, bend(angle, 1.5)].into(),
                morphs: None,
            }),
            ..Figure::default()
        }
    }

    #[test]
    fn the_shader_is_valid_and_lays_out_what_it_gets() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(Default::default(), Default::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        // As the shader lays them out.
        assert_eq!((REST, POINT, size_of::<Job>()), (48, 24, 32));
    }

    #[test]
    fn each_vertex_moves_by_its_joints_mixed_by_their_weights() {
        let f = bar(std::f32::consts::FRAC_PI_2).skinned();
        assert!(f.skin.is_none());
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
        // The lower row stays, the upper one turns a quarter and stretches.
        assert!(near(f.positions[0], Vec3::new(-0.3, 0.0, 0.0)));
        assert!(
            near(f.positions[5], Vec3::new(-1.0, 1.45, 0.0)),
            "{:?}",
            f.positions[5]
        );
        assert!(
            near(f.positions[4], Vec3::new(-1.0, 0.55, 0.0)),
            "{:?}",
            f.positions[4]
        );
        // Halfway between (0.3, 1) on joint 0 and (0, 1.45) on joint 1.
        assert!(
            near(f.positions[3], Vec3::new(0.15, 1.225, 0.0)),
            "{:?}",
            f.positions[3]
        );
        assert!(
            f.normals.iter().all(|n| near(*n, -Vec3::Z)),
            "{:?}",
            f.normals
        );
        let plain = Figure::default();
        assert_eq!(plain.skinned(), plain);
    }

    #[test]
    fn without_joints_every_vertex_moves_by_the_first_matrix() {
        let mut f = bar(0.0);
        f.skin = Some(Skin {
            matrices: vec![bend(std::f32::consts::PI, 1.0)].into(),
            ..Skin::default()
        });
        let moved = f.skinned();
        assert!((moved.positions[0] - Vec3::new(0.3, 2.0, 0.0)).length() < 1e-5);
        f.skin = Some(Skin::default());
        assert_eq!(f.skinned().positions, f.positions);
    }

    /// A page takes what fits and then the next begins, also when only the poses are full.
    /// 65,536 targets of 65,536 vertices are 0 in 32 bits, which would fit any buffer.
    #[test]
    fn the_sizes_of_a_mesh_do_not_wrap() {
        assert_eq!(sizes(1 << 16, 1 << 16)[1], POINT << 32);
        assert_eq!(sizes(u64::MAX, 2), [u64::MAX; 3]);
    }

    #[test]
    fn each_page_takes_only_what_fits_the_device() {
        let (mut points, mut poses) = (vec![], vec![]);
        let mut take = |each: [u64; 2], left: usize| {
            let fits = room([&mut points, &mut poses], each, 100, left);
            *points.last_mut().unwrap() += each[0] * fits as u64;
            *poses.last_mut().unwrap() += each[1] * fits as u64;
            (fits, points.clone(), poses.clone())
        };
        assert_eq!(take([30, 1], 5), (3, vec![90], vec![3]));
        assert_eq!(take([30, 1], 2), (2, vec![90, 60], vec![5]));
        assert_eq!(take([1, 50], 9), (1, vec![90, 61], vec![55]));
        assert_eq!(take([1, 50], 8), (2, vec![90, 63], vec![55, 100]));
        // One that fills a page alone.
        assert_eq!(take([100, 100], 1).0, 1);
    }

    #[test]
    fn the_sphere_of_a_skinned_figure_holds_it_in_every_pose() {
        for angle in [0.0, 0.7, 2.0, -3.0] {
            let f = if angle > 1.0 {
                morphed(bar(angle), false)
            } else {
                bar(angle)
            };
            let (middle, radius) = f.own_sphere();
            let middle = middle.unwrap();
            for p in f.skinned().positions.iter() {
                assert!((*p - middle).length() <= radius * 1.0001, "{angle}: {p:?}");
            }
            let (at, reach) = f.bounds();
            assert!((at - f.at.position - middle).length() < 1e-5);
            assert!((reach - radius).abs() < 1e-5);
        }
    }

    /// `figure` with two morph targets: one leans it, and turns its normals, the other widens it.
    fn morphed(mut figure: Figure, flat: bool) -> Figure {
        let lean = |p: &Vec3| Vec3::new(0.0, 0.0, -0.3 * p.y);
        let widen = |p: &Vec3| Vec3::new(p.x, 0.0, 0.2 * p.x);
        let skin = figure.skin.as_mut().expect("it has one");
        skin.morphs = Some(Morphs {
            targets: [
                MorphTarget {
                    positions: figure.positions.iter().map(lean).collect(),
                    normals: vec![Vec3::new(0.4, 0.3, 0.0); figure.positions.len()],
                },
                MorphTarget {
                    positions: figure.positions.iter().map(widen).collect(),
                    normals: vec![],
                },
            ]
            .into(),
            weights: [0.8, -0.5].into(),
            flat,
        });
        figure
    }

    /// As the importer makes a mesh without normals: each triangle has its own three vertices.
    fn flat(figure: &Figure) -> Figure {
        let pick = |v: &[Vec3]| figure.indices.iter().map(|&i| v[i as usize]).collect();
        let skin = figure.skin.as_ref().expect("it has one");
        let at = || figure.indices.iter().map(|&i| i as usize);
        Figure {
            positions: pick(&figure.positions),
            normals: pick(&figure.normals),
            indices: (0..).take(figure.indices.len()).collect(),
            skin: Some(Skin {
                joints: at().map(|i| skin.joints[i]).collect(),
                weights: at().map(|i| skin.weights[i]).collect(),
                ..skin.clone()
            }),
            ..figure.clone()
        }
    }

    #[test]
    fn morph_targets_add_to_the_vertices_before_the_joints_move_them() {
        let mut f = morphed(bar(0.0), false);
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-5;
        let moved = f.skinned();
        // (0.3, 1, 0) leans by 0.8 * (0, 0, -0.3) and widens by -0.5 * (0.3, 0, 0.06). Half of
        // joint 1 then stretches X by 1.5.
        assert!(
            near(moved.positions[3], Vec3::new(0.15 * 1.25, 1.0, -0.27)),
            "{:?}",
            moved.positions[3]
        );
        let lit = Vec3::new(0.32, 0.24, -1.0).normalized().unwrap();
        assert!(near(moved.normals[0], lit), "{:?}", moved.normals[0]);
        // A flat one takes the normal of its face.
        let mut faces = morphed(flat(&bar(0.0)), true);
        faces.skin.as_mut().unwrap().matrices = [IDENTITY; 2].into();
        let faces = faces.skinned();
        let [a, b, c] = [0, 1, 2].map(|i| faces.positions[i]);
        let face = (b - a).cross(c - a).normalized().unwrap();
        assert!(near(faces.normals[0], face), "{:?}", faces.normals[0]);
        // Without weights it is the mesh as it was.
        let morphs = f.skin.as_mut().unwrap().morphs.as_mut().unwrap();
        morphs.weights = [].into();
        assert_eq!(f.skinned(), bar(0.0).skinned());
    }

    const VIEW: View = View {
        eye: Vec3::ZERO,
        target: Vec3::Z,
        angle: 1.0,
        to_sun: Vec3::new(0.3, 1.0, -0.6),
        shadows: 10.0,
        sight: 100.0,
    };

    fn draw(gpu: &Gpu, renderer: &mut Renderer, figures: &[Figure]) -> Vec<u8> {
        let canvas = Canvas::new(gpu, [64, 64]);
        renderer.draw_with_figures(gpu, &canvas.frame(), &VIEW, &[], &[], figures);
        canvas.read(gpu).unwrap()
    }

    /// The card if there is one, or else one that draws nothing, and whether it draws.
    fn card(real: Result<Gpu, crate::Error>, noop: Gpu) -> (Gpu, bool) {
        real.map(|gpu| (gpu, true)).unwrap_or_else(|e| {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "SKIPPED the pixels of skins: {e}");
            (noop, false)
        })
    }

    /// The largest difference of a colour.
    fn off(a: &[u8], b: &[u8]) -> Option<u8> {
        a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max()
    }

    /// The card moves the vertices as the processor does, and the picture shows the pose.
    #[test]
    fn the_card_skins_as_the_processor_does() {
        let (gpu, draws) = card(pollster::block_on(Gpu::new()), Gpu::noop());
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let plain = |f: &Figure| Figure {
            skin: None,
            ..f.clone()
        };
        let beside = |mut f: Figure, x: f32| {
            f.at.position.x = x;
            f
        };
        // A mesh with five targets, so that their weights take more than one vector.
        let mut many = morphed(bar(0.4), false);
        let morphs = many.skin.as_mut().unwrap().morphs.as_mut().unwrap();
        let [lean, widen] = [0, 1].map(|i| morphs.targets[i].clone());
        let still = MorphTarget::default();
        morphs.targets = [still.clone(), widen, still.clone(), still, lean].into();
        morphs.weights = [1.0, 0.7, 1.0, 1.0, 0.9].into();
        let of_one_mesh = bar(1.1);
        let mut other_pose = beside(of_one_mesh.clone(), 1.0);
        other_pose.skin.as_mut().unwrap().matrices = [IDENTITY, bend(-0.9, 0.8)].into();
        for posed in [
            vec![bar(1.1)],
            vec![of_one_mesh, other_pose],
            vec![morphed(bar(0.5), false)],
            vec![morphed(flat(&bar(0.5)), true)],
            vec![beside(bar(0.2), -1.0), many],
        ] {
            // Another figure first, without a skin.
            let before = beside(plain(&bar(0.0)), -5.0);
            let with = |f: &dyn Fn(&Figure) -> Figure| -> Vec<Figure> {
                std::iter::once(before.clone())
                    .chain(posed.iter().map(f))
                    .collect()
            };
            let on_card = draw(&gpu, &mut renderer, &with(&Figure::clone));
            let on_processor = draw(&gpu, &mut renderer, &with(&Figure::skinned));
            let unposed = draw(&gpu, &mut renderer, &with(&plain));
            renderer.complete().unwrap();
            if draws {
                let off = off(&on_card, &on_processor);
                assert!(off <= Some(2), "the card skins otherwise: {off:?}");
                let differ = on_card.iter().zip(&unposed).filter(|(a, b)| a != b).count();
                assert!(differ > 100, "the pose shows: {differ}");
            }
        }
    }

    /// Frames send a mesh once, for any number of figures and poses, and the card frees it when
    /// nobody holds it, or when no frame used it for a while.
    #[test]
    fn a_mesh_stays_on_the_card_while_frames_use_it() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let figure = morphed(bar(0.0), false);
        let posed = |angle: f32| {
            let mut f = figure.clone();
            let skin = f.skin.as_mut().unwrap();
            skin.matrices = [IDENTITY, bend(angle, 1.0)].into();
            // An empty part is the same mesh wherever it is.
            f.uvs = Arc::from([]);
            f
        };
        for i in 0..5_u8 {
            let angle = f32::from(i);
            draw(&gpu, &mut renderer, &[posed(angle), posed(-angle)]);
            assert_eq!(renderer.skinned_meshes(), (1, 1, 1));
        }
        // Another mesh, for one frame, whose owner then lets go of it.
        draw(&gpu, &mut renderer, &[posed(0.0), bar(1.0)]);
        assert_eq!(renderer.skinned_meshes(), (2, 2, 1));
        draw(&gpu, &mut renderer, &[posed(0.0)]);
        assert_eq!(renderer.skinned_meshes(), (1, 2, 1));
        // Held, but no frame draws it.
        for _ in 0..KEPT {
            draw(&gpu, &mut renderer, &[]);
        }
        assert_eq!(renderer.skinned_meshes(), (1, 2, 1));
        draw(&gpu, &mut renderer, &[]);
        assert_eq!(renderer.skinned_meshes(), (0, 2, 1));
        draw(&gpu, &mut renderer, &[posed(0.0)]);
        assert_eq!(renderer.skinned_meshes(), (1, 3, 1));
    }

    /// `figure` with more vertices, which no triangle uses, for a mesh of many bytes.
    fn padded(mut figure: Figure, count: usize) -> Figure {
        fn pad<T: Copy>(all: &Arc<[T]>, count: usize) -> Arc<[T]> {
            let more = all.iter().copied().cycle();
            more.take(count).collect()
        }
        figure.positions = pad(&figure.positions, count);
        figure.normals = pad(&figure.normals, count);
        if let Some(skin) = &mut figure.skin {
            skin.joints = pad(&skin.joints, count);
            skin.weights = pad(&skin.weights, count);
        }
        figure
    }

    /// On a card whose buffers hold 2 MB, a few figures need several. They look as on
    /// one with room, and one mesh that is too large alone is an error that names the limit (#1029).
    #[test]
    fn figures_beyond_one_buffer_go_to_several() {
        const LIMIT: u64 = 2_000_000;
        let [real, noop] = Gpu::small(LIMIT);
        let (small, draws) = card(real, noop.unwrap());
        // 960 kB of moved vertices each, from a mesh of 1.92 MB.
        let skinned = padded(bar(0.0), 40_000);
        let row = |skin: bool| -> Vec<Figure> {
            (0..6_u8)
                .map(|i| {
                    let mut f = skinned.clone();
                    f.at.position.x = f32::from(i) * 0.6 - 1.5;
                    let matrices = [IDENTITY, bend(0.2 * f32::from(i), 1.0)].into();
                    f.skin.as_mut().unwrap().matrices = matrices;
                    if skin { f } else { f.skinned() }
                })
                .collect()
        };
        let mut renderer = Renderer::new(&small, Canvas::FORMAT);
        let on_small = [true, false].map(|skin| {
            let picture = draw(&small, &mut renderer, &row(skin));
            renderer.complete().unwrap();
            picture
        });
        assert_eq!(renderer.skinned_meshes(), (1, 1, 3), "two in each buffer");
        if draws {
            let large = pollster::block_on(Gpu::new()).unwrap();
            let mut roomy = Renderer::new(&large, Canvas::FORMAT);
            let picture = draw(&large, &mut roomy, &row(true));
            assert!(off(&picture, &on_small[0]) <= Some(2));
            assert!(off(&picture, &on_small[1]) <= Some(2));
        }
        for skin in [true, false] {
            let mut large = padded(bar(0.0), 60_000);
            if !skin {
                large = large.skinned();
            }
            let mut figures = row(skin);
            let fine = draw(&small, &mut renderer, &figures);
            figures.push(large);
            assert_eq!(
                draw(&small, &mut renderer, &figures),
                fine,
                "the rest shows"
            );
            let why = renderer.complete().unwrap_err().to_string();
            assert!(why.contains("at most 2000000"), "{why}");
            draw(&small, &mut renderer, &figures[..1]);
            renderer.complete().unwrap();
        }
    }

    /// More figures than the instances or the looks of a frame may hold are left out, not a crash.
    #[test]
    fn a_frame_with_too_many_figures_says_so() {
        let [_, noop] = Gpu::small(2_000_000);
        let gpu = noop.unwrap();
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let one = Figure {
            skin: None,
            ..bar(0.0)
        };
        draw(&gpu, &mut renderer, &vec![one.clone(); 7_800]);
        renderer.complete().unwrap();
        draw(&gpu, &mut renderer, &vec![one; 8_000]);
        let why = renderer.complete().unwrap_err().to_string();
        assert!(why.contains("7811 figures"), "{why}");
    }
}
