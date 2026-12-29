//! Culling on the graphics card, in two passes with a pyramid of depth, and the indirect draws
//! that follow it. See `cull.wgsl`.
//!
//! The scene first draws what was visible in the last frame. The farthest depth of its pixels
//! becomes a pyramid, with [`Passes::depth_pyramid`]. Then each instance that the view holds is
//! tested against it, and those that show and weren't drawn are drawn. Moving occluders need
//! nothing baked: the pyramid is this frame's.
//!
//! Each batch is one indirect draw in each pass. Where the card has `first_instance` in indirect
//! draws, batches that share a pipeline and pictures go out as one multi-draw. A browser has
//! neither, so there each batch is a draw of its own, its instances at the start of a slice.

use crate::Gpu;
use crate::post::{Camera, Chain, Passes, Reduce};
use crate::view::Matrix;
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::ops::Range;
use wgpu::{BufferUsages, ShaderStages};

/// The target of the pyramid.
const HIZ: &str = "hiz";
/// Levels of the pyramid. A 1920 by 1080 frame ends at 15 by 8 texels.
const LEVELS: u32 = 8;
/// Of one draw of [`wgpu::util::DrawIndexedIndirectArgs`].
const ARGS: usize = 5;

/// What one batch draws, as an instanced draw would: its indices and its instances.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Batch {
    pub indices: Range<u32>,
    pub base: i32,
    pub instances: Range<u32>,
}

/// As `Params` in `cull.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    picture_from_world: Matrix,
    eye: [f32; 3],
    near: f32,
    forward: [f32; 3],
    bounds_at: u32,
    batches: u32,
    args_at: u32,
    pad: [u32; 2],
}

pub(crate) struct Culler {
    early: wgpu::ComputePipeline,
    late: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    farthest: wgpu::RenderPipeline,
    /// The pyramid of the farthest linear depth.
    chain: Chain,
    params: wgpu::Buffer,
    input: wgpu::Buffer,
    out: wgpu::Buffer,
    /// Whether each instance was visible, for [`Culler::capacity`] instances, then the draws.
    state: wgpu::Buffer,
    capacity: usize,
    /// For the early pass, which reads no pyramid.
    empty: wgpu::TextureView,
    batches: usize,
    /// Whether an indirect draw may start at an instance other than 0.
    first_instance: bool,
}

impl Culler {
    /// # Panics
    /// Never: its passes are known to be right.
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let storage = |read_only| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cull"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(1, storage(true)),
                entry(2, storage(true)),
                entry(3, storage(false)),
                entry(4, storage(false)),
                entry(
                    5,
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cull"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cull.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cull.wgsl").into()),
        });
        let compute = |entry| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let depth = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cull_depth.wgsl"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cull_depth.wgsl").into()),
        });
        let farthest = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("farthest"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &depth,
                entry_point: Some("full_screen"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &depth,
                entry_point: Some("farthest"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::R32Float.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let empty = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("no pyramid"),
                size: wgpu::Extent3d::default(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
                texture_binding_view_dimension: None,
            })
            .create_view(&Default::default());
        let chain = Chain::new(gpu, &pyramid()).expect("the pyramid's passes are right");
        let buffer = |label, size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        Self {
            early: compute("early"),
            late: compute("late"),
            layout,
            farthest,
            chain,
            params: buffer(
                "cull params",
                size_of::<Params>() as u64,
                BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            ),
            input: buffer(
                "cull input",
                16,
                BufferUsages::STORAGE | BufferUsages::COPY_DST,
            ),
            out: buffer("culled", 64, BufferUsages::STORAGE | BufferUsages::VERTEX),
            state: buffer(
                "cull state",
                64,
                // A test reads it back.
                BufferUsages::STORAGE
                    | BufferUsages::INDIRECT
                    | BufferUsages::COPY_DST
                    | BufferUsages::COPY_SRC,
            ),
            capacity: 0,
            empty,
            batches: 0,
            first_instance: device
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE),
        }
    }

    /// Whether the draws of [`Culler::draw`] may cover several batches, and start at their own
    /// first instance in [`Culler::out`]. Else each needs [`Culler::out`] from its first.
    pub fn multi(&self) -> bool {
        self.first_instance
    }

    /// Where the drawn instances are, each at its place in the frame's instances.
    pub fn out(&self) -> &wgpu::Buffer {
        &self.out
    }

    /// Sends the batches of a frame, the sphere around each of the `instances`, `instance` bytes
    /// each, and the view. A frame with more instances than ever forgets which were visible: it
    /// draws them all late.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        picture_from_world: Matrix,
        camera: &Camera,
        batches: &[Batch],
        bounds: &[(Vec3, f32)],
        instance: usize,
    ) {
        let device = &gpu.device;
        let grow = |buffer: &mut wgpu::Buffer, bytes: u64| {
            if bytes > buffer.size() {
                *buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("cull"),
                    size: bytes.next_power_of_two(),
                    usage: buffer.usage(),
                    mapped_at_creation: false,
                });
            }
        };
        let count = bounds.len();
        if count > self.capacity {
            self.capacity = count.next_power_of_two();
        }
        let args_at = self.capacity;
        grow(
            &mut self.state,
            ((args_at + 2 * batches.len() * ARGS) * 4) as u64,
        );
        grow(&mut self.out, (instance * count.max(1)) as u64);
        let mut input: Vec<[u32; 4]> = batches
            .iter()
            .map(|b| [b.instances.start, b.instances.len() as u32, 0, 0])
            .collect();
        let bounds_at = input.len();
        input.extend(
            bounds
                .iter()
                .map(|(c, r)| [c.x, c.y, c.z, *r].map(f32::to_bits)),
        );
        let input: &[u8] = bytemuck::cast_slice(&input);
        grow(&mut self.input, input.len().max(16) as u64);
        gpu.queue.write_buffer(&self.input, 0, input);
        let args: Vec<u32> = [false, true]
            .into_iter()
            .flat_map(|_| batches)
            .flat_map(|b| {
                let first = if self.first_instance {
                    b.instances.start
                } else {
                    0
                };
                #[allow(clippy::cast_sign_loss)] // As the card reads it.
                let base = b.base as u32;
                [b.indices.len() as u32, 0, b.indices.start, base, first]
            })
            .collect();
        if !args.is_empty() {
            let at = (args_at * 4) as u64;
            gpu.queue
                .write_buffer(&self.state, at, bytemuck::cast_slice(&args));
        }
        let params = Params {
            picture_from_world,
            eye: [camera.eye.x, camera.eye.y, camera.eye.z],
            near: camera.near,
            forward: [camera.forward.x, camera.forward.y, camera.forward.z],
            bounds_at: u32::try_from(bounds_at).expect("fewer batches than memory holds"),
            batches: u32::try_from(batches.len()).expect("fewer batches than memory holds"),
            args_at: u32::try_from(args_at).expect("fewer instances than memory holds"),
            pad: [0; 2],
        };
        gpu.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        self.batches = batches.len();
    }

    fn group(
        &self,
        gpu: &Gpu,
        instances: &wgpu::Buffer,
        hiz: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let entries = [
            self.params.as_entire_binding(),
            self.input.as_entire_binding(),
            instances.as_entire_binding(),
            self.out.as_entire_binding(),
            self.state.as_entire_binding(),
            wgpu::BindingResource::TextureView(hiz),
        ];
        let entries: Vec<_> = (0..)
            .zip(entries)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cull"),
            layout: &self.layout,
            entries: &entries,
        })
    }

    fn dispatch(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::ComputePipeline,
        group: &wgpu::BindGroup,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        if self.batches == 0 {
            return;
        }
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("cull"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, group, &[]);
        let groups = u32::try_from(self.batches.min(65_535)).expect("at most 65,535");
        pass.dispatch_workgroups(groups, 1, 1);
    }

    /// Keeps the instances that were visible in the last frame and that the view holds.
    pub fn early(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        instances: &wgpu::Buffer,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let group = self.group(gpu, instances, &self.empty);
        self.dispatch(encoder, &self.early, &group, timestamps);
    }

    /// The pyramid from `depth`, the scene's depth with several samples, as the early pass left
    /// it.
    pub fn pyramid(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        depth: &wgpu::TextureView,
        size: [u32; 2],
        camera: &Camera,
    ) {
        self.chain.prepare(gpu, size, 1);
        let target = self
            .chain
            .input(0, crate::post::DEPTH)
            .create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("farthest"),
            layout: &self.farthest.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(depth),
            }],
        });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("farthest"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.farthest);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.chain.run(gpu, encoder, std::slice::from_ref(camera));
    }

    /// Tests each instance against the pyramid, keeps those that show and weren't drawn early,
    /// and remembers which show.
    pub fn late(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        instances: &wgpu::Buffer,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let hiz = self.chain.output(0, HIZ).create_view(&Default::default());
        let group = self.group(gpu, instances, &hiz);
        self.dispatch(encoder, &self.late, &group, timestamps);
    }

    /// Draws `batches` of the early or the late pass, with the index buffer and the instances of
    /// [`Culler::out`] set: as one multi-draw if [`Culler::multi`], else one batch.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, batches: Range<usize>, late: bool) {
        let slot = if late { self.batches } else { 0 } + batches.start;
        let at = ((self.capacity + slot * ARGS) * 4) as u64;
        let count = u32::try_from(batches.len()).expect("at most the batches");
        if count == 1 {
            pass.draw_indexed_indirect(&self.state, at);
        } else {
            pass.multi_draw_indexed_indirect(&self.state, at, count);
        }
    }

    /// How many instances the early and the late draws of the last frame drew, for a test.
    #[cfg(test)]
    pub fn drawn(&self, gpu: &Gpu) -> [u32; 2] {
        let bytes = ((self.capacity + 2 * self.batches * ARGS) * 4) as u64;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cull state copy"),
            size: bytes.max(4),
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.state, 0, &buffer, 0, bytes);
        gpu.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |_| ());
        gpu.wait().expect("the card answers");
        let words: Vec<u32> = bytemuck::cast_slice(&buffer.get_mapped_range(..).unwrap()).to_vec();
        let args = &words[self.capacity..];
        let sum = |pass: usize| {
            (0..self.batches)
                .map(|b| args[(pass * self.batches + b) * ARGS + 1])
                .sum()
        };
        [sum(0), sum(1)]
    }
}

/// The farthest linear depth of each block, at [`LEVELS`] sizes.
fn pyramid() -> Passes {
    let mut passes = Passes::default();
    passes.depth_pyramid(HIZ, LEVELS, Reduce::Most);
    passes
}

#[cfg(test)]
mod tests {
    /// Both shaders parse and pass naga's checks, as a browser would ask.
    #[test]
    fn the_shaders_are_valid() {
        for source in [include_str!("cull.wgsl"), include_str!("cull_depth.wgsl")] {
            let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| {
                panic!("{}", e.emit_to_string(source));
            });
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::default(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        }
    }

    /// The texel of `level` that a pixel of level 0 lands in, as the pyramid's passes halve each
    /// level: texel `t` of a level `w` wide covers `t * W / w` up to `(t + 1) * W / w` of the
    /// level `W` wide before it.
    fn lands(x: u32, mut wide: u32, level: u32) -> u32 {
        let mut t = x;
        for _ in 0..level {
            let w = (wide / 2).max(1);
            t = (0..w)
                .find(|&p| t < ((p + 1) * wide / w).max(p * wide / w + 1))
                .unwrap_or(w - 1);
            wide = w;
        }
        t
    }

    /// `cull.wgsl` reads from two texels before where the ratio of the sizes puts a pixel to one
    /// after. More would cull what shows.
    #[test]
    fn a_pixel_lands_near_where_the_ratio_puts_it() {
        for wide in [1, 2, 3, 7, 64, 97, 191, 192, 1080, 1366] {
            for level in 0..8 {
                let w = (wide >> level).max(1);
                #[allow(clippy::cast_precision_loss)]
                let ratio = w as f32 / wide as f32;
                for x in 0..wide {
                    let t = i64::from(lands(x, wide, level));
                    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
                    let guess = (x as f32 * ratio).floor() as i64;
                    assert!(
                        (guess - 2..=guess + 1).contains(&t),
                        "{x} of {wide} at level {level}: {t}, not near {guess}"
                    );
                }
            }
        }
    }
}
