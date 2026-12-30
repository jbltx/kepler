//! Culling on the graphics card, in two passes with a pyramid of depth, and the indirect draws
//! that follow it. See `cull.wgsl`.
//!
//! The scene first draws what was visible in the last frame, for its depth. The farthest depth of
//! its pixels becomes a pyramid, with [`Passes::depth_pyramid`]. Then each instance that the view
//! holds is tested against it, and the scene draws again from a clear start: all that show, in the
//! order of the frame. Drawing the early ones twice keeps the order on depth ties, so the picture
//! doesn't depend on the last frame. Moving occluders need nothing baked: the pyramid is this
//! frame's.
//!
//! Each batch is one indirect draw in each pass. Where the card has `first_instance` in indirect
//! draws, batches that share a pipeline and pictures go out as one multi-draw. A browser has
//! neither, so there each batch is a draw of its own, its instances at the start of a slice.

use crate::Gpu;
use crate::post::{Camera, Chain, Passes, Reduce};
use crate::stats::{Culled, Heard, Meter};
use crate::view::Matrix;
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::ops::Range;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use wgpu::{BufferUsages, ShaderStages};

/// The target of the pyramid.
const HIZ: &str = "hiz";
/// The time of the pyramid, in the stats.
pub(crate) const PYRAMID: &str = "cull pyramid";
/// Levels of the pyramid. A 1920 by 1080 frame ends at 15 by 9 texels.
const LEVELS: u32 = 8;
/// Of one draw of [`wgpu::util::DrawIndexedIndirectArgs`].
const ARGS: usize = 5;
/// What a triangle that isn't drawn saves, as bytes of memory traffic: its vertices, and their
/// binning on a tiled card. A guess, from about 1.5 billion triangles a second and 400 GB/s of
/// an M1 Max.
pub(crate) const TRIANGLE_BYTES: u64 = 256;
/// Frames that culling stays off after a frame in which it didn't pay, before it tries again.
pub(crate) const RETRY: u32 = 120;
/// Frames whose answers may wait for the card at once. One more isn't asked.
const ANSWERS: usize = 3;

/// Whether culling runs in a frame. It costs what the first pass of the scene costs: the layers
/// written, the depth stored and read again for the pyramid, and the triangles of what was
/// visible in the last frame, which the second pass draws again. It saves the triangles it hides. So it runs only where hiding them all could pay, and stays off for a
/// while after the card said that what it hid didn't.
#[derive(Debug, Default)]
pub(crate) struct Switch {
    off_for: u32,
}

impl Switch {
    /// Whether to cull a frame that may hide `triangles` at most, where culling costs `cost`
    /// bytes, from [`split_cost`].
    pub fn on(&mut self, triangles: u64, cost: u64) -> bool {
        if !pays(triangles, cost) {
            return false;
        }
        if self.off_for > 0 {
            self.off_for -= 1;
            return false;
        }
        true
    }

    /// What the card said of a frame that culled: it didn't draw `hidden` triangles. Whether
    /// that paid.
    pub fn heard(&mut self, hidden: u64, cost: u64) -> bool {
        let paid = pays(hidden, cost);
        if !paid {
            self.off_for = RETRY;
        }
        paid
    }

    /// Frames that culling still rests.
    pub fn resting(&self) -> u32 {
        self.off_for
    }
}

fn pays(triangles: u64, cost: u64) -> bool {
    triangles.saturating_mul(TRIANGLE_BYTES) > cost
}

/// Bytes that the first pass of the scene costs, with layers of `colors` bytes in all and a
/// depth of `depth` bytes, all samples counted: it writes the layers, which a card that doesn't
/// tile can't skip, and stores the depth, which the pyramid reads. The second pass starts from a
/// clear picture, so it loads nothing.
pub(crate) fn split_cost(colors: u64, depth: u64) -> u64 {
    colors + 2 * depth
}

const FREE: u8 = 0;
const RECORDED: u8 = 1;
const MAPPING: u8 = 2;
const READY: u8 = 3;
const FAILED: u8 = 4;

/// The counts of the draws of a frame that culled, on their way back from the card.
struct Answer {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// The instances and the triangles of one instance, of each batch.
    batches: Vec<(u32, u64)>,
    cost: u64,
    /// Which ask this was, counted from 1: slots are reused out of order.
    asked: u64,
}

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
    /// Of the picture, in pixels.
    size: [u32; 2],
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
    switch: Switch,
    answers: Vec<Answer>,
    /// Answers asked for so far, for [`Answer::asked`].
    asked: u64,
    /// Of the frame being drawn, as [`Answer::batches`] and [`Answer::cost`].
    sizes: Vec<(u32, u64)>,
    cost: u64,
    /// What the culling of the last frame chose and heard, for the stats.
    culled: Culled,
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
            switch: Switch::default(),
            answers: (0..ANSWERS)
                .map(|_| Answer {
                    buffer: buffer(
                        "cull answer",
                        64,
                        BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                    ),
                    state: Arc::new(AtomicU8::new(FREE)),
                    batches: vec![],
                    cost: 0,
                    asked: 0,
                })
                .collect(),
            asked: 0,
            sizes: vec![],
            cost: 0,
            culled: Culled::default(),
        }
    }

    /// What this frame chose, and the last answer of the card.
    pub fn culled(&self) -> Culled {
        self.culled
    }

    /// Reads what the card said of earlier frames.
    pub fn hear(&mut self, gpu: &Gpu) {
        // Natively, the callbacks of `map_async` run only in a poll.
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        // Oldest first, so that the newest of the answers ready is the one that stays heard.
        for i in oldest_first(self.answers.iter().map(|a| a.asked)) {
            let answer = &mut self.answers[i];
            match answer.state.load(Ordering::Acquire) {
                READY => {
                    if let Ok(bytes) = answer.buffer.slice(..).get_mapped_range() {
                        let words: &[u32] = bytemuck::cast_slice(&bytes);
                        let [early, late] = drawn(words, &answer.batches);
                        let hidden = hidden(words, &answer.batches);
                        let paid = self.switch.heard(hidden, answer.cost);
                        self.culled.heard = Some(Heard {
                            instances: answer.batches.iter().map(|b| b.0).sum(),
                            early,
                            late,
                            hidden,
                            paid,
                        });
                    }
                    answer.buffer.unmap();
                    answer.state.store(FREE, Ordering::Release);
                }
                FAILED => answer.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
    }

    /// Notes what this frame chose: culling `on` or not, where its `batches` cost `cost` bytes.
    pub fn chose(&mut self, on: bool, batches: &[Batch], cost: u64) {
        self.culled.on = on;
        self.culled.resting = self.switch.resting();
        self.culled.hideable = hideable(batches);
        self.culled.cost = cost;
        if on {
            self.cost = cost;
        }
    }

    /// Whether to cull this frame, whose `batches` cost `cost` bytes to cull, from
    /// [`split_cost`]. First it reads what the card said of earlier frames.
    pub fn wanted(&mut self, gpu: &Gpu, batches: &[Batch], cost: u64) -> bool {
        self.hear(gpu);
        self.switch.on(hideable(batches), cost)
    }

    /// Asks for the counts of this frame's draws, after [`Culler::late`], if a slot is free.
    fn ask(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder) {
        let bytes = (2 * self.batches * ARGS * 4) as u64;
        let Some(answer) = self
            .answers
            .iter_mut()
            .find(|a| a.state.load(Ordering::Acquire) == FREE)
        else {
            return;
        };
        if bytes == 0 {
            return;
        }
        if answer.buffer.size() < bytes {
            answer.buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cull answer"),
                size: bytes.next_power_of_two(),
                usage: BufferUsages::MAP_READ | BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        let at = (self.capacity * 4) as u64;
        encoder.copy_buffer_to_buffer(&self.state, at, &answer.buffer, 0, bytes);
        answer.batches.clone_from(&self.sizes);
        answer.cost = self.cost;
        self.asked += 1;
        answer.asked = self.asked;
        answer.state.store(RECORDED, Ordering::Release);
    }

    /// Call it after the frame is sent: the card answers when it is done.
    pub fn submitted(&self) {
        for answer in &self.answers {
            if answer.state.load(Ordering::Acquire) != RECORDED {
                continue;
            }
            answer.state.store(MAPPING, Ordering::Release);
            let state = answer.state.clone();
            answer
                .buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |result| {
                    let to = if result.is_ok() { READY } else { FAILED };
                    state.store(to, Ordering::Release);
                });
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
            // `pyramid` writes it, which knows the picture.
            size: [0; 2],
        };
        gpu.queue
            .write_buffer(&self.params, 0, bytemuck::bytes_of(&params));
        self.batches = batches.len();
        self.sizes = batches
            .iter()
            .map(|b| (b.instances.len() as u32, triangles(b)))
            .collect();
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
        meter: &mut Meter,
    ) {
        self.chain.prepare(gpu, padded(size), 1);
        let offset = std::mem::offset_of!(Params, size) as u64;
        gpu.queue
            .write_buffer(&self.params, offset, bytemuck::cast_slice(&size));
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
        let timed = meter.pass(PYRAMID);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("farthest"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        // The padding is the nearest depth, which no block's farthest is below.
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: meter.render(timed),
                ..Default::default()
            });
            #[allow(clippy::cast_precision_loss)] // A picture's size.
            pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
            pass.set_pipeline(&self.farthest);
            pass.set_bind_group(0, &group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.chain.run_measured(
            gpu,
            encoder,
            std::slice::from_ref(camera),
            meter,
            Some(PYRAMID),
        );
    }

    /// Bytes of the pyramid and the depth it starts from, once a frame has made them.
    pub fn bytes(&self) -> u64 {
        self.chain.bytes()
    }

    /// Tests each instance against the pyramid, keeps those that show, also those drawn early,
    /// and remembers them.
    pub fn late(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        instances: &wgpu::Buffer,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        let hiz = self.chain.output(0, HIZ).create_view(&Default::default());
        let group = self.group(gpu, instances, &hiz);
        self.dispatch(encoder, &self.late, &group, timestamps);
        self.ask(gpu, encoder);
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

    /// The words of [`Culler::state`] after the last frame, for a test.
    #[cfg(test)]
    pub fn state(&self, gpu: &Gpu) -> Vec<u32> {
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
        bytemuck::cast_slice(&buffer.get_mapped_range(..).unwrap()).to_vec()
    }

    /// How many instances the early and the late draws of the last frame drew, for a test.
    #[cfg(test)]
    pub fn drawn(&self, gpu: &Gpu) -> [u32; 2] {
        let words = self.state(gpu);
        let args = &words[self.capacity..];
        let sum = |pass: usize| {
            (0..self.batches)
                .map(|b| args[(pass * self.batches + b) * ARGS + 1])
                .sum()
        };
        [sum(0), sum(1)]
    }
}

/// Triangles of all instances of `batches`: the most that culling hides.
fn hideable(batches: &[Batch]) -> u64 {
    batches
        .iter()
        .map(|b| triangles(b) * u64::from(b.instances.len() as u32))
        .sum()
}

/// Instances that the early and the late draws in `words` drew, of `batches` as
/// [`Answer::batches`].
fn drawn(words: &[u32], batches: &[(u32, u64)]) -> [u32; 2] {
    let n = batches.len();
    [0, 1].map(|pass| {
        (0..n)
            .filter_map(|b| words.get((pass * n + b) * ARGS + 1))
            .sum()
    })
}

/// Triangles of one instance of `batch`.
fn triangles(batch: &Batch) -> u64 {
    u64::from(batch.indices.len() as u32 / 3)
}

/// The indices of answers, from when each was `asked`, the oldest first.
fn oldest_first(asked: impl Iterator<Item = u64>) -> Vec<usize> {
    let mut order: Vec<(u64, usize)> = asked.zip(0..).collect();
    order.sort_unstable();
    order.into_iter().map(|(_, i)| i).collect()
}

/// Triangles that culling saved, of `batches` as [`Answer::batches`]: those of each batch's
/// instances less those that the draws in `words`, the early then the late pass's, drew. The late
/// pass draws again what the early one drew, so a frame that hides little saves nothing.
fn hidden(words: &[u32], batches: &[(u32, u64)]) -> u64 {
    let n = batches.len();
    let drawn = |pass: usize, b: usize| words.get((pass * n + b) * ARGS + 1).copied();
    (0..n)
        .map(|b| {
            let (instances, triangles) = batches[b];
            let drawn = drawn(0, b).unwrap_or(instances) + drawn(1, b).unwrap_or(instances);
            u64::from(instances.saturating_sub(drawn)) * triangles
        })
        .sum()
}

/// The size of the pyramid's level 0 for a picture of `size`: the next multiple of the block of
/// its last level, so that each level is exactly half the one before. Texel `t` of level `l` then
/// covers pixels `t << l` up to `(t + 1) << l`, and `cull.wgsl` reads only the texels that a
/// rectangle covers. Without, a level of odd size makes some texels cover three texels of the one
/// before, and the test must read around where a pixel lands.
fn padded(size: [u32; 2]) -> [u32; 2] {
    size.map(|s| s.max(1).next_multiple_of(1 << (LEVELS - 1)))
}

/// The farthest linear depth of each block, at [`LEVELS`] sizes.
fn pyramid() -> Passes {
    let mut passes = Passes::default();
    passes.depth_pyramid(HIZ, LEVELS, Reduce::Most);
    passes
}

#[cfg(test)]
mod tests {
    use super::*;
    const WORDS: u32 = 15;

    /// A few figures can't pay for the second pass, even if all were hidden: the frame draws in
    /// one pass, as without culling.
    #[test]
    fn culling_runs_only_where_hiding_every_triangle_would_pay() {
        let mut switch = Switch::default();
        let cost = split_cost(1000, 500);
        assert_eq!(cost, 2000);
        let few = cost / TRIANGLE_BYTES;
        assert!(!switch.on(few, cost));
        assert!(switch.on(few + 1, cost));
        assert!(!switch.on(0, 0));
    }

    /// After a frame whose culling hid too little, culling waits [`RETRY`] frames, then tries
    /// again. A frame that hid enough changes nothing.
    #[test]
    fn culling_that_hides_too_little_rests_then_tries_again() {
        let mut switch = Switch::default();
        let (many, cost) = (1_000_000, 1000);
        switch.heard(cost / TRIANGLE_BYTES, cost);
        for _ in 0..RETRY {
            assert!(!switch.on(many, cost));
        }
        assert!(switch.on(many, cost));
        switch.heard(cost / TRIANGLE_BYTES + 1, cost);
        assert!(switch.on(many, cost));
    }

    /// The triangles of each batch's instances that neither pass drew.
    #[test]
    fn the_hidden_triangles_are_those_neither_pass_drew() {
        // Two batches: 10 instances of 4 triangles, 6 of 100. Early drew 3 and 1, late 2 and 5.
        let mut words = vec![0; 4 * ARGS];
        for (slot, drawn) in [3, 1, 2, 5].into_iter().enumerate() {
            words[slot * ARGS + 1] = drawn;
        }
        assert_eq!(hidden(&words, &[(10, 4), (6, 100)]), 5 * 4);
        // An answer cut short counts nothing as hidden.
        assert_eq!(hidden(&words[..ARGS * 2], &[(10, 4), (6, 100)]), 0);
    }

    /// A slot freed early is reused while a later one waits: when both answer before the next
    /// read, the answer in the first slot is the newer and is read last, so it stays heard.
    #[test]
    fn answers_are_read_in_the_order_they_were_asked() {
        assert_eq!(oldest_first([4, 3, 0].into_iter()), [2, 1, 0]);
        assert_eq!(oldest_first([1, 2, 3].into_iter()), [0, 1, 2]);
    }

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

    /// With level 0 padded, each pixel lands in the texel `pixel >> level` of every level, as
    /// `cull.wgsl` reads it. Reading fewer texels would cull what shows.
    #[test]
    fn a_padded_pyramid_halves_exactly() {
        for wide in [1, 2, 3, 7, 64, 97, 191, 192, 1080, 1366, 1920] {
            let [padded, _] = padded([wide, 1]);
            assert!(padded >= wide);
            for level in 0..LEVELS {
                for x in 0..wide {
                    let t = lands(x, padded, level);
                    assert_eq!(t, x >> level, "{x} of {wide} at level {level}");
                }
            }
        }
    }

    /// A culler that has tested `spheres` against a depth with a wall below row `roof` of a
    /// picture of `size`, at `wall` metres, and sky above. Whether it kept each.
    fn kept(gpu: &Gpu, size: [u32; 2], roof: u32, wall: f32, spheres: &[(Vec3, f32)]) -> Vec<bool> {
        use crate::view::View;
        let view = View {
            eye: Vec3::ZERO,
            target: Vec3::Z,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        };
        #[allow(clippy::cast_precision_loss)] // Small pictures.
        let aspect = size[0] as f32 / size[1] as f32;
        let camera = Camera::of(&view, aspect);
        let m = camera.picture_from_world;
        let raw = (m[2][2] * wall + m[3][2]) / (m[2][3] * wall + m[3][3]);
        #[allow(clippy::cast_precision_loss)]
        let top = 1.0 - 2.0 * roof as f32 / size[1] as f32;
        let device = &gpu.device;
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("wall"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 4,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth = depth.create_view(&Default::default());
        let source = format!(
            "@vertex fn wall(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {{
                var c = array<vec2f, 6>(vec2f(-1.0, -1.0), vec2f(1.0, -1.0), vec2f(-1.0, {top:?}),
                    vec2f(1.0, -1.0), vec2f(1.0, {top:?}), vec2f(-1.0, {top:?}));
                return vec4f(c[i], {raw:?}, 1.0);
            }}"
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wall"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("wall"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("wall"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: 4,
                ..Default::default()
            },
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let n = u32::try_from(spheres.len()).expect("a few");
        let batches = [Batch {
            indices: 0..3,
            base: 0,
            instances: 0..n,
        }];
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("instances"),
            size: u64::from(n.max(1)) * u64::from(WORDS) * 4,
            usage: BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let mut culler = Culler::new(gpu);
        culler.prepare(gpu, m, &camera, &batches, spheres, WORDS as usize * 4);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("wall"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&pipeline);
            pass.draw(0..6, 0..1);
        }
        let mut meter = Meter::default();
        culler.pyramid(gpu, &mut encoder, &depth, size, &camera, &mut meter);
        culler.late(gpu, &mut encoder, &instances, None);
        gpu.queue.submit([encoder.finish()]);
        culler.state(gpu)[..spheres.len()]
            .iter()
            .map(|&w| w != 0)
            .collect()
    }

    /// The pixels of the rectangle around the cube around a sphere, down, as `cull.wgsl` finds
    /// them before it widens them by one: the top left and the bottom right.
    fn rectangle(m: &Matrix, size: [u32; 2], c: Vec3, r: f32) -> ([f32; 2], [f32; 2]) {
        let (mut low, mut high) = ([f32::MAX; 2], [f32::MIN; 2]);
        for k in 0..8 {
            let s = |bit: u32| if k & bit == 0 { -r } else { r };
            let q = [c.x + s(1), c.y + s(2), c.z + s(4), 1.0];
            let clip: [f32; 4] =
                std::array::from_fn(|row| (0..4).map(|col| m[col][row] * q[col]).sum());
            for axis in 0..2 {
                low[axis] = low[axis].min(clip[axis] / clip[3]);
                high[axis] = high[axis].max(clip[axis] / clip[3]);
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let [w, h] = size.map(|s| s as f32);
        (
            [(low[0] * 0.5 + 0.5) * w, (-high[1] * 0.5 + 0.5) * h],
            [(high[0] * 0.5 + 0.5) * w, (-low[1] * 0.5 + 0.5) * h],
        )
    }

    /// Figures behind a house: those whose rectangle reaches above the roof show, and culling
    /// keeps them. Those whose rectangle is its own size below the roof are hidden: the test reads
    /// no sky above the roof, nor anything beside the rectangle. Before the pyramid was padded,
    /// it read up to two texels before the rectangle, and kept many of those.
    #[test]
    fn figures_well_below_the_roof_are_hidden_and_those_above_it_kept() {
        // Without a card, a device that draws nothing still checks each call.
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the tightness of culling: {e}");
                (Gpu::noop(), false)
            }
        };
        // Neither side a multiple of a block: some levels have an odd size.
        let size = [200, 120];
        let roof = 37;
        let aspect = 200.0 / 120.0;
        let m = crate::view::View {
            eye: Vec3::ZERO,
            target: Vec3::Z,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        }
        .matrix(aspect);
        let mut spheres = vec![];
        for r in [0.05, 0.1, 0.2, 0.4, 0.8] {
            for step in 0..80_u16 {
                let y = 4.0 - f32::from(step) * 0.1;
                let x = f32::from(step % 9) * 0.7 - 3.0;
                spheres.push((Vec3::new(x, y, 20.0), r));
            }
        }
        let kept = kept(&gpu, size, roof, 10.0, &spheres);
        assert_eq!(kept.len(), spheres.len());
        #[allow(clippy::cast_precision_loss)]
        let roof = roof as f32;
        let (mut above, mut below) = (0, 0);
        for (&(c, r), kept) in spheres.iter().zip(kept) {
            let (a, b) = rectangle(&m, size, c, r);
            if a[0] < 1.0 || b[0] > 199.0 || b[1] > 119.0 || a[1] < 0.0 {
                continue;
            }
            let extent = (b[0] - a[0]).max(b[1] - a[1]) + 2.0;
            if a[1] - 1.0 < roof {
                above += 1;
                // A device that draws nothing keeps nothing.
                assert!(
                    kept || !draws,
                    "{c:?} {r} reaches above the roof: {a:?} {b:?}"
                );
            } else if a[1] - 1.0 - extent >= roof {
                below += 1;
                assert!(!kept, "{c:?} {r} is well below the roof: {a:?} {b:?}");
            }
        }
        assert!(
            above > 10 && below > 100,
            "enough figures: {above} above, {below} below"
        );
    }
}
