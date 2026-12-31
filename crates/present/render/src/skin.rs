//! Figures whose joints move their vertices. The mesh goes to the graphics card as it is, and a
//! compute pass moves each vertex there by the matrices of its joints, mixed by their weights,
//! before anything draws. The processor then never touches a moved vertex.

use crate::Figure;
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::ops::Range;
use std::sync::Arc;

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
        let (positions, normals) = (0..self.positions.len())
            .map(|v| {
                let m = skin.of(v);
                let (p, n) = (self.positions[v], self.normals[v]);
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
    /// and its radius. Each joint moves the sphere around the mesh somewhere, and a vertex is a
    /// mix of where its joints move it: so the sphere around all those spheres holds it.
    pub(crate) fn own_sphere(&self) -> (Option<Vec3>, f32) {
        let (middle, radius) = crate::sphere(&self.positions);
        let (Some(middle), Some(skin)) = (middle, &self.skin) else {
            return (middle, radius);
        };
        let moved: Vec<(Vec3, f32)> = skin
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

/// One vertex for the compute pass to move: which, by which joints, and how much each.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Item {
    /// Among the vertices of the frame. On the card, the first float of the vertex in what its
    /// chunk binds: see [`chunks`].
    vertex: u32,
    /// Where the matrices of its figure start among those of the frame, or of its chunk.
    first: u32,
    /// Four joints of 16 bits, two in each.
    joints: [u32; 2],
    weights: [f32; 4],
}

/// Adds an item for each vertex of `figure` from `base` on, and its matrices. Nothing for a
/// figure without a skin.
pub(crate) fn items(
    figure: &Figure,
    base: u32,
    items: &mut Vec<Item>,
    matrices: &mut Vec<[f32; 16]>,
) {
    let Some(skin) = &figure.skin else {
        return;
    };
    let first = u32::try_from(matrices.len()).expect("fewer matrices than memory holds");
    matrices.extend_from_slice(&skin.matrices);
    if skin.matrices.is_empty() {
        matrices.push(IDENTITY);
    }
    let pack = |j: [u16; 4]| {
        let j = j.map(u32::from);
        [j[0] | j[1] << 16, j[2] | j[3] << 16]
    };
    items.extend((0..figure.positions.len()).map(|v| {
        let (joints, weights) = match skin.joints.get(v).zip(skin.weights.get(v)) {
            Some((&j, &w)) => (pack(j), w),
            None => ([0; 2], [1.0, 0.0, 0.0, 0.0]),
        };
        Item {
            vertex: base + u32::try_from(v).expect("fewer vertices than memory holds"),
            first,
            joints,
            weights,
        }
    }));
}

const SHADER: &str = include_str!("skin.wgsl");
const GROUP: u32 = 64;
/// The most workgroups on one axis that every graphics card dispatches.
const ROW: u32 = 65_535;

/// The compute pass that moves the vertices of the figures with a skin.
pub(crate) struct Skinner {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    items: wgpu::Buffer,
    matrices: wgpu::Buffer,
}

impl Skinner {
    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin"),
            entries: &[storage(0, false), storage(1, true), storage(2, true)],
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
        let storage = wgpu::BufferUsages::STORAGE;
        Self {
            pipeline,
            layout,
            items: crate::renderer::buffer(device, 1 << 12, storage),
            matrices: crate::renderer::buffer(device, 1 << 12, storage),
        }
    }

    /// Moves the vertices of `items` in `vertices` by `matrices`, before what the queue gets next.
    pub(crate) fn run(
        &mut self,
        gpu: &crate::Gpu,
        vertices: &wgpu::Buffer,
        items: &[Item],
        matrices: &[[f32; 16]],
    ) {
        if items.is_empty() {
            return;
        }
        let device = &gpu.device;
        let limits = device.limits();
        let align = u64::from(limits.min_storage_buffer_offset_alignment);
        let chunks = chunks(
            items,
            matrices.len(),
            align,
            limits.max_storage_buffer_binding_size,
        );
        // Each chunk's items start where a binding may start.
        let per = usize::try_from(align / ITEM).unwrap_or(1).max(1);
        let mut all: Vec<Item> = vec![];
        let mut starts = vec![];
        for chunk in &chunks {
            all.resize(all.len().next_multiple_of(per), Item::default());
            starts.push(all.len() as u64 * ITEM);
            all.extend_from_slice(&chunk.items);
        }
        let storage = wgpu::BufferUsages::STORAGE;
        crate::renderer::write(gpu, &mut self.items, bytemuck::cast_slice(&all), storage);
        crate::renderer::write(
            gpu,
            &mut self.matrices,
            bytemuck::cast_slice(matrices),
            storage,
        );
        fn range(binding: u32, buffer: &wgpu::Buffer, at: Range<u64>) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer,
                    offset: at.start,
                    size: wgpu::BufferSize::new(at.end - at.start),
                }),
            }
        }
        let groups: Vec<_> = chunks
            .iter()
            .zip(starts)
            .map(|(chunk, start)| {
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("skin"),
                    layout: &self.layout,
                    entries: &[
                        range(0, vertices, chunk.vertices.clone()),
                        range(
                            1,
                            &self.items,
                            start..start + chunk.items.len() as u64 * ITEM,
                        ),
                        range(2, &self.matrices, chunk.matrices.clone()),
                    ],
                });
                let count = u32::try_from(chunk.items.len())
                    .expect("fewer vertices than memory holds")
                    .div_ceil(GROUP);
                (group, count)
            })
            .collect();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("skin"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            for (group, count) in &groups {
                pass.set_bind_group(0, group, &[]);
                pass.dispatch_workgroups((*count).min(ROW), count.div_ceil(ROW), 1);
            }
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

const ITEM: u64 = size_of::<Item>() as u64;
const MATRIX: u64 = size_of::<[f32; 16]>() as u64;
const VERTEX: u64 = size_of::<crate::mesh::Vertex>() as u64;

/// A part of the frame's skinning whose bindings each fit the device: its items, with `vertex`
/// as the first float of the vertex and `first` as the first matrix, both within its own ranges;
/// and the bytes of the vertex buffer and of the matrices that it binds.
#[derive(Debug, PartialEq)]
struct Chunk {
    items: Vec<Item>,
    vertices: Range<u64>,
    matrices: Range<u64>,
}

/// Splits `items`, in the order of their vertices, into chunks whose bindings are at most `limit`
/// bytes and start at a multiple of `align`. Each binds only the vertices and matrices it moves,
/// never the unused end of a buffer. A figure's matrices stay together.
fn chunks(items: &[Item], matrices: usize, align: u64, limit: u64) -> Vec<Chunk> {
    let floor = |bytes: u64, to: u64| bytes / to * to;
    // A matrix offset is a whole matrix too.
    let matrix_align = align.max(MATRIX);
    // Where the matrices of the figure of each item end: at the next figure's first, or the end.
    let mut ends = vec![0u64; items.len()];
    let mut end = matrices as u64;
    for i in (0..items.len()).rev() {
        ends[i] = end;
        if i > 0 && items[i - 1].first != items[i].first {
            end = u64::from(items[i].first);
        }
    }
    let mut out: Vec<Chunk> = vec![];
    for (item, &matrix_end) in items.iter().zip(&ends) {
        let vertex = u64::from(item.vertex) * VERTEX;
        let first = u64::from(item.first) * MATRIX;
        let fits = out.last().is_some_and(|c| {
            c.vertices.start <= vertex
                && c.matrices.start <= first
                && vertex + VERTEX - c.vertices.start <= limit
                && matrix_end * MATRIX - c.matrices.start <= limit
                && (c.items.len() as u64 + 1) * ITEM <= limit
        });
        if !fits {
            let start = floor(vertex, align);
            let matrices = floor(first, matrix_align);
            out.push(Chunk {
                items: vec![],
                vertices: start..start,
                matrices: matrices..matrices,
            });
        }
        let chunk = out.last_mut().expect("pushed above");
        chunk.vertices.end = chunk.vertices.end.max(vertex + VERTEX);
        chunk.matrices.end = chunk.matrices.end.max(matrix_end * MATRIX);
        let rebased = |n: u64| u32::try_from(n).expect("fewer vertices than memory holds");
        chunk.items.push(Item {
            vertex: rebased((vertex - chunk.vertices.start) / 4),
            first: rebased((first - chunk.matrices.start) / MATRIX),
            ..*item
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh::Vertex;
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
            }),
            ..Figure::default()
        }
    }

    #[test]
    fn the_shader_is_valid_and_steps_through_whole_vertices() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(Default::default(), Default::default())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        // The card finds a vertex by its first float, and its position and normal there.
        assert_eq!(VERTEX % 4, 0);
        assert_eq!(std::mem::offset_of!(Vertex, normal), 12);
        assert_eq!(size_of::<Item>(), 32, "as the shader lays out an item");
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
        let mut items_ = vec![];
        let mut matrices = vec![];
        items(&f, 7, &mut items_, &mut matrices);
        assert_eq!(matrices, [IDENTITY]);
        assert_eq!(items_[1].vertex, 8);
        assert_eq!(items_[1].weights, [1.0, 0.0, 0.0, 0.0]);
    }

    /// Items of three figures, the middle one large: every binding of every chunk fits the limit
    /// and starts aligned, and each item still finds its own vertex and matrices.
    #[test]
    fn each_chunk_binds_only_what_fits_the_device() {
        let mut all = vec![];
        let mut matrices = vec![];
        let mut base = 3;
        for (count, joints) in [(5, 2), (300, 7), (4, 1)] {
            let f = Figure {
                positions: vec![Vec3::ZERO; count].into(),
                normals: vec![Vec3::Y; count].into(),
                skin: Some(Skin {
                    joints: vec![[0, 1, 0, 0]; count].into(),
                    weights: vec![[0.5, 0.5, 0.0, 0.0]; count].into(),
                    matrices: vec![IDENTITY; joints].into(),
                }),
                ..Figure::default()
            };
            items(&f, base, &mut all, &mut matrices);
            base += u32::try_from(count).unwrap() + 2;
        }
        let (align, limit) = (256, 4096);
        let chunks = chunks(&all, matrices.len(), align, limit);
        assert!(chunks.len() > 2, "the large figure is split");
        let mut found = vec![];
        for c in &chunks {
            for at in [&c.vertices, &c.matrices] {
                assert_eq!(at.start % align, 0);
                assert!(at.end - at.start <= limit, "{at:?}");
            }
            assert!(c.items.len() as u64 * ITEM <= limit);
            for i in &c.items {
                let float = c.vertices.start / 4 + u64::from(i.vertex);
                assert_eq!(float % (VERTEX / 4), 0, "a whole vertex");
                assert!(float * 4 + VERTEX <= c.vertices.end);
                let first = c.matrices.start / MATRIX + u64::from(i.first);
                found.push((float * 4 / VERTEX, first, i.joints, i.weights));
            }
        }
        let want: Vec<_> = all
            .iter()
            .map(|i| (u64::from(i.vertex), u64::from(i.first), i.joints, i.weights))
            .collect();
        assert_eq!(found, want);
        // Each figure's matrices are bound with it.
        let last = chunks.last().unwrap();
        assert_eq!(last.matrices.end, matrices.len() as u64 * MATRIX);
        // A device with room for all binds them as one, but only what they use.
        let one = super::chunks(&all, matrices.len(), align, 1 << 30);
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].vertices, 0..(u64::from(base) - 2) * VERTEX);
    }

    #[test]
    fn joints_go_to_the_card_two_in_each_word() {
        let mut f = bar(0.0);
        let skin = f.skin.as_mut().unwrap();
        skin.joints = vec![[1, 2, 3, 65_535]; 6].into();
        let (mut items_, mut matrices) = (vec![], vec![[0.0; 16]]);
        items(&f, 0, &mut items_, &mut matrices);
        assert_eq!(items_[0].first, 1);
        assert_eq!(items_[0].joints, [1 | 2 << 16, 3 | 65_535 << 16]);
        assert_eq!(matrices.len(), 3);
    }

    #[test]
    fn the_sphere_of_a_skinned_figure_holds_it_in_every_pose() {
        for angle in [0.0, 0.7, 2.0, -3.0] {
            let f = bar(angle);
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

    /// The card moves the vertices as the processor does, and the picture shows the pose.
    #[test]
    fn the_card_skins_as_the_processor_does() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the pixels of skins: {e}");
                (Gpu::noop(), false)
            }
        };
        let view = View {
            eye: Vec3::ZERO,
            target: Vec3::Z,
            angle: 1.0,
            to_sun: Vec3::new(0.3, 1.0, -0.6),
            shadows: 10.0,
            sight: 100.0,
        };
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let mut picture = |figures: &[Figure]| {
            let canvas = Canvas::new(&gpu, [64, 64]);
            renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &[], &[], figures);
            canvas.read(&gpu).unwrap()
        };
        let posed = bar(1.1);
        // Another figure first, so that the skinned one starts past the first vertex.
        let mut before = bar(0.0);
        before.skin = None;
        before.at.position.x = -5.0;
        let on_card = picture(&[before.clone(), posed.clone()]);
        let on_processor = picture(&[before.clone(), posed.skinned()]);
        let unposed = picture(&[
            before,
            Figure {
                skin: None,
                ..posed
            },
        ]);
        if draws {
            let off = |a: &[u8], b: &[u8]| a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max();
            assert!(
                off(&on_card, &on_processor) <= Some(2),
                "the card skins otherwise"
            );
            let differ = on_card.iter().zip(&unposed).filter(|(a, b)| a != b).count();
            assert!(differ > 100, "the pose shows: {differ}");
        }
    }
}
