//! Runs a checked [`Passes`] on the graphics card, for each view of a frame.

use super::check::{self, Bound, Plan, Slot, Slots};
use super::{Format, Kind, Passes, Size};
use crate::stats::Meter;
use crate::view::{FAR, Matrix, NEAR};
use crate::{Error, Gpu, View};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::task::{Context, Poll, Waker};
use wgpu::{BufferUsages, ShaderStages, TextureUsages};

/// What a view sees from, for the passes that rebuild positions from depth. Each view of a frame
/// has its own, such as each eye of a headset.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    /// From the world to the picture, without jitter.
    pub picture_from_world: Matrix,
    pub eye: Vec3,
    /// Of length one.
    pub right: Vec3,
    pub up: Vec3,
    pub forward: Vec3,
    /// Half the width and half the height of the picture at a depth of one metre.
    pub ray: [f32; 2],
    pub near: f32,
    pub far: f32,
}

impl Camera {
    /// For a picture `aspect` times wider than high.
    #[must_use]
    pub fn of(view: &View, aspect: f32) -> Self {
        let ((right, up, back), ray) = view.frame(aspect);
        Self {
            picture_from_world: view.matrix(aspect),
            eye: view.eye,
            right,
            up,
            forward: -back,
            ray,
            near: NEAR,
            far: FAR,
        }
    }

    /// The matrix moved by `pixels` on a picture of `size` pixels, right and down.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
    pub fn jittered(&self, pixels: [f32; 2], [width, height]: [u32; 2]) -> Matrix {
        let mut m = self.picture_from_world;
        let (x, y) = (
            2.0 * pixels[0] / width as f32,
            -2.0 * pixels[1] / height as f32,
        );
        for column in &mut m {
            column[0] += x * column[3];
            column[1] += y * column[3];
        }
        m
    }
}

/// As `Frame` in the prelude.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
pub(crate) struct FrameData {
    pub size: [f32; 2],
    pub texel: [f32; 2],
    pub jitter: [f32; 2],
    pub ray: [f32; 2],
    pub near: f32,
    pub far: f32,
    pub index: u32,
    pub history: f32,
    pub picture_from_world: Matrix,
    pub previous_picture_from_world: Matrix,
    pub eye: [f32; 3],
    pub view: u32,
    pub right: [f32; 3],
    pub padding_right: f32,
    pub up: [f32; 3],
    pub padding_up: f32,
    pub forward: [f32; 3],
    pub padding_forward: f32,
}

enum Pipeline {
    Render(wgpu::RenderPipeline),
    Compute(wgpu::ComputePipeline),
}

/// The textures and groups of one view.
struct ViewState {
    /// For each target, its slots.
    textures: Vec<Vec<wgpu::Texture>>,
    /// For each step.
    frames: Vec<wgpu::Buffer>,
    common: Vec<wgpu::BindGroup>,
    /// For each parity, for each step: what it reads, and the view it writes.
    groups: [Vec<(wgpu::BindGroup, wgpu::TextureView)>; 2],
    /// Frames since its history was cleared.
    index: u32,
    previous: Option<Matrix>,
}

/// A checked [`Passes`], ready to run.
pub struct Chain {
    plan: Plan,
    /// For the steps that fit at this size.
    slots: Slots,
    jitter: bool,
    pipelines: Vec<Pipeline>,
    common_layout: wgpu::BindGroupLayout,
    read_layouts: Vec<wgpu::BindGroupLayout>,
    values: Vec<wgpu::Buffer>,
    linear: wgpu::Sampler,
    nearest: wgpu::Sampler,
    size: [u32; 2],
    views: Vec<ViewState>,
}

const ALL: ShaderStages = ShaderStages::VERTEX_FRAGMENT.union(ShaderStages::COMPUTE);

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: ALL,
        ty,
        count: None,
    }
}

fn dimension(size: Size) -> wgpu::TextureViewDimension {
    match size {
        Size::Volume(_) => wgpu::TextureViewDimension::D3,
        _ => wgpu::TextureViewDimension::D2,
    }
}

/// What a future gives if it is ready at once, as wgpu's are natively.
fn now<F: Future>(future: F) -> Option<F::Output> {
    let mut future = std::pin::pin!(future);
    match future
        .as_mut()
        .poll(&mut Context::from_waker(Waker::noop()))
    {
        Poll::Ready(out) => Some(out),
        Poll::Pending => None,
    }
}

impl Chain {
    /// Checks `passes`: names, sizes, the order of writes and reads, and each shader as a browser
    /// would. Then makes its pipelines.
    ///
    /// # Errors
    /// Says what is wrong, and in which pass. Draw without post effects then.
    pub fn new(gpu: &Gpu, passes: &Passes) -> Result<Self, Error> {
        let plan = check::plan(passes)?;
        let device = &gpu.device;
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let common_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post common"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
                entry(
                    3,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                ),
            ],
        });
        let mut pipelines = vec![];
        let mut read_layouts = vec![];
        let mut values = vec![];
        for step in &plan.steps {
            let mut entries: Vec<_> = (0..)
                .zip(&step.reads)
                .map(|(binding, read)| {
                    let target = &plan.targets[read.target];
                    entry(
                        binding,
                        wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float {
                                filterable: target.format == Format::Color,
                            },
                            view_dimension: dimension(target.size),
                            multisampled: false,
                        },
                    )
                })
                .collect();
            let out = &plan.targets[step.write.target];
            if step.kind == Kind::Compute {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: u32::try_from(entries.len()).expect("few reads"),
                    visibility: ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: out.format.wgpu(),
                        view_dimension: dimension(out.size),
                    },
                    count: None,
                });
            }
            let reads = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(&step.label),
                entries: &entries,
            });
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(&step.label),
                bind_group_layouts: &[Some(&common_layout), Some(&reads)],
                immediate_size: 0,
            });
            let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(&step.label),
                source: wgpu::ShaderSource::Wgsl(step.source.as_str().into()),
            });
            pipelines.push(match step.kind {
                Kind::Fragment => Pipeline::Render(device.create_render_pipeline(
                    &wgpu::RenderPipelineDescriptor {
                        label: Some(&step.label),
                        layout: Some(&layout),
                        vertex: wgpu::VertexState {
                            module: &module,
                            entry_point: Some("full_screen"),
                            compilation_options: Default::default(),
                            buffers: &[],
                        },
                        primitive: Default::default(),
                        depth_stencil: None,
                        multisample: Default::default(),
                        fragment: Some(wgpu::FragmentState {
                            module: &module,
                            entry_point: Some(&step.entry),
                            compilation_options: Default::default(),
                            targets: &[Some(out.format.wgpu().into())],
                        }),
                        multiview_mask: None,
                        cache: None,
                    },
                )),
                Kind::Compute => Pipeline::Compute(device.create_compute_pipeline(
                    &wgpu::ComputePipelineDescriptor {
                        label: Some(&step.label),
                        layout: Some(&layout),
                        module: &module,
                        entry_point: Some(&step.entry),
                        compilation_options: Default::default(),
                        cache: None,
                    },
                )),
            });
            read_layouts.push(reads);
            let bytes: Vec<u8> = if step.values.is_empty() {
                vec![0; 4]
            } else {
                bytemuck::cast_slice(&step.values).to_vec()
            };
            values.push(wgpu::util::DeviceExt::create_buffer_init(
                device,
                &wgpu::util::BufferInitDescriptor {
                    label: Some("post values"),
                    contents: &bytes,
                    usage: BufferUsages::STORAGE,
                },
            ));
        }
        // Natively the answer is there at once. A browser answers later, and its error handler
        // catches what naga didn't.
        if let Some(Some(e)) = now(scope.pop()) {
            return Err(Error::new(format!("post passes: {e}")));
        }
        let sampler = |filter| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("post"),
                mag_filter: filter,
                min_filter: filter,
                ..Default::default()
            })
        };
        Ok(Self {
            slots: check::slots(&plan, &vec![true; plan.steps.len()]),
            plan,
            jitter: passes.jitter,
            pipelines,
            common_layout,
            read_layouts,
            values,
            linear: sampler(wgpu::FilterMode::Linear),
            nearest: sampler(wgpu::FilterMode::Nearest),
            size: [0, 0],
            views: vec![],
        })
    }

    /// Makes the targets for `views` views of `size` pixels, unless it has them. New targets have
    /// no history.
    pub fn prepare(&mut self, gpu: &Gpu, size: [u32; 2], views: usize) {
        let size = size.map(|s| s.max(1));
        if self.size == size && self.views.len() == views {
            return;
        }
        self.size = size;
        let runs: Vec<bool> = (0..self.plan.steps.len()).map(|i| self.fits(i)).collect();
        self.slots = check::slots(&self.plan, &runs);
        self.views = (0..views).map(|_| self.view_state(gpu)).collect();
    }

    /// How many levels a target really has at this size.
    fn levels(&self, target: usize) -> u32 {
        let t = &self.plan.targets[target];
        let [w, h, _] = t.size.pixels(self.size);
        t.levels.min(32 - w.max(h).leading_zeros())
    }

    /// A step that needs a level the targets don't have at this size is left out.
    fn fits(&self, step: usize) -> bool {
        let step = &self.plan.steps[step];
        std::iter::once(&step.write)
            .chain(&step.reads)
            .all(|b| b.level.is_none_or(|l| l < self.levels(b.target)))
    }

    #[allow(clippy::too_many_lines)] // One texture, group and view after the other.
    fn view_state(&self, gpu: &Gpu) -> ViewState {
        let device = &gpu.device;
        let textures: Vec<Vec<wgpu::Texture>> = (0..self.plan.targets.len())
            .map(|i| {
                let t = &self.plan.targets[i];
                let [width, height, depth] = t.size.pixels(self.size);
                let volume = matches!(t.size, Size::Volume(_));
                let mut usage = TextureUsages::TEXTURE_BINDING
                    | TextureUsages::STORAGE_BINDING
                    | TextureUsages::COPY_SRC
                    | TextureUsages::COPY_DST;
                if !volume {
                    usage |= TextureUsages::RENDER_ATTACHMENT;
                }
                (0..t.slots)
                    .map(|_| {
                        let texture = device.create_texture(&wgpu::TextureDescriptor {
                            label: Some(&t.name),
                            size: wgpu::Extent3d {
                                width,
                                height,
                                depth_or_array_layers: depth,
                            },
                            mip_level_count: self.levels(i),
                            sample_count: 1,
                            dimension: if volume {
                                wgpu::TextureDimension::D3
                            } else {
                                wgpu::TextureDimension::D2
                            },
                            format: t.format.wgpu(),
                            usage,
                            view_formats: &[],
                            texture_binding_view_dimension: None,
                        });
                        if let Some(contents) = &t.contents {
                            upload(gpu, &texture, t.format, contents);
                        }
                        texture
                    })
                    .collect()
            })
            .collect();
        let frames: Vec<_> = self
            .plan
            .steps
            .iter()
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("post frame"),
                    size: size_of::<FrameData>() as u64,
                    usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let common = frames
            .iter()
            .zip(&self.values)
            .map(|(frame, values)| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("post common"),
                    layout: &self.common_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: frame.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: values.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.linear),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.nearest),
                        },
                    ],
                })
            })
            .collect();
        let groups = [0, 1].map(|parity| {
            let view_of = |bound: &Bound, at: Slot| {
                let texture = &textures[bound.target][slot(at, parity)];
                let (base, count) = match bound.level {
                    Some(level) => (level.min(texture.mip_level_count() - 1), Some(1)),
                    None => (0, None),
                };
                texture.create_view(&wgpu::TextureViewDescriptor {
                    base_mip_level: base,
                    mip_level_count: count,
                    ..Default::default()
                })
            };
            (0..self.plan.steps.len())
                .map(|i| {
                    let step = &self.plan.steps[i];
                    let mut views: Vec<_> = step
                        .reads
                        .iter()
                        .zip(&self.slots.reads[i])
                        .map(|(bound, at)| view_of(bound, *at))
                        .collect();
                    let write = view_of(&step.write, self.slots.writes[i]);
                    if step.kind == Kind::Compute {
                        views.push(write.clone());
                    }
                    let entries: Vec<_> = (0..)
                        .zip(&views)
                        .map(|(binding, view)| wgpu::BindGroupEntry {
                            binding,
                            resource: wgpu::BindingResource::TextureView(view),
                        })
                        .collect();
                    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some(&step.label),
                        layout: &self.read_layouts[i],
                        entries: &entries,
                    });
                    (group, write)
                })
                .collect()
        });
        ViewState {
            textures,
            frames,
            common,
            groups,
            index: 0,
            previous: None,
        }
    }

    /// Whether the camera moves inside a pixel each frame, see [`Passes::jitter`].
    pub(crate) fn jitters(&self) -> bool {
        self.jitter
    }

    /// Where the camera of a view is inside a pixel this frame, in pixels. Move its picture by
    /// as much, see [`Camera::jittered`]. Zero without [`Passes::jitter`].
    #[must_use]
    pub fn jitter(&self, view: usize) -> [f32; 2] {
        match (self.jitter, self.views.get(view)) {
            (true, Some(state)) => super::jitter(state.index),
            _ => [0.0; 2],
        }
    }

    /// The textures of the scene's [`INPUTS`](super::INPUTS) for a view, to draw into.
    pub fn input(&self, view: usize, name: &str) -> &wgpu::Texture {
        let i = super::INPUTS
            .iter()
            .position(|n| *n == name)
            .expect("one of the inputs");
        &self.views[view].textures[i][0]
    }

    /// Where the passes of the last frame left a target of a view.
    pub fn output(&self, view: usize, name: &str) -> &wgpu::Texture {
        let state = &self.views[view];
        let target = self.target(name);
        let parity = (state.index.wrapping_sub(1) % 2) as usize;
        &state.textures[target][slot(self.slots.last[target], parity)]
    }

    fn target(&self, name: &str) -> usize {
        self.plan
            .targets
            .iter()
            .position(|t| t.name == name)
            .unwrap_or_else(|| panic!("no target `{name}`"))
    }

    /// Runs the passes for each view, after the scene filled its inputs. `cameras` has one camera
    /// for each view of [`Chain::prepare`].
    ///
    /// # Panics
    /// If there are more cameras than views.
    pub fn run(&mut self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, cameras: &[Camera]) {
        self.run_measured(gpu, encoder, cameras, &mut Meter::default(), None);
    }

    /// As [`Chain::run`], with each pass timed as its stage: what its label says before `: `, or
    /// `named` for all.
    #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
    pub(crate) fn run_measured(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        cameras: &[Camera],
        meter: &mut Meter,
        named: Option<&str>,
    ) {
        for (v, camera) in cameras.iter().enumerate() {
            let jitter = self.jitter(v);
            let state = &self.views[v];
            let parity = (state.index % 2) as usize;
            for (i, step) in self.plan.steps.iter().enumerate() {
                if !self.fits(i) {
                    continue;
                }
                let texture = &state.textures[step.write.target][0];
                let level = step.write.level.unwrap_or(0);
                let [w, h] =
                    [texture.width(), texture.height()].map(|s| (s >> level).max(1) as f32);
                let frame = FrameData {
                    size: [w, h],
                    texel: [1.0 / w, 1.0 / h],
                    jitter,
                    ray: camera.ray,
                    near: camera.near,
                    far: camera.far,
                    index: state.index,
                    history: if state.index > 0 { 1.0 } else { 0.0 },
                    picture_from_world: camera.picture_from_world,
                    previous_picture_from_world: state
                        .previous
                        .unwrap_or(camera.picture_from_world),
                    eye: array(camera.eye),
                    view: u32::try_from(v).expect("few views"),
                    right: array(camera.right),
                    padding_right: 0.0,
                    up: array(camera.up),
                    padding_up: 0.0,
                    forward: array(camera.forward),
                    padding_forward: 0.0,
                };
                gpu.queue
                    .write_buffer(&state.frames[i], 0, bytemuck::bytes_of(&frame));
                let (group, write) = &state.groups[parity][i];
                let stage = named.unwrap_or_else(|| {
                    step.label.split_once(": ").map_or(&*step.label, |(s, _)| s)
                });
                let timed = meter.pass(stage);
                match &self.pipelines[i] {
                    Pipeline::Render(pipeline) => {
                        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: Some(&step.label),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: write,
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            timestamp_writes: meter.render(timed),
                            ..Default::default()
                        });
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &state.common[i], &[]);
                        pass.set_bind_group(1, group, &[]);
                        pass.draw(0..3, 0..1);
                    }
                    Pipeline::Compute(pipeline) => {
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some(&step.label),
                            timestamp_writes: meter.compute(timed),
                        });
                        pass.set_pipeline(pipeline);
                        pass.set_bind_group(0, &state.common[i], &[]);
                        pass.set_bind_group(1, group, &[]);
                        let d = texture.depth_or_array_layers();
                        let [x, y, z] = step.workgroup.map(|n| n.max(1));
                        let [w, h] = [w, h].map(|s| s as u32);
                        pass.dispatch_workgroups(w.div_ceil(x), h.div_ceil(y), d.div_ceil(z));
                    }
                }
            }
            let state = &mut self.views[v];
            state.index += 1;
            state.previous = Some(camera.picture_from_world);
        }
    }

    /// Bytes of the targets of every view.
    pub(crate) fn bytes(&self) -> u64 {
        self.views
            .iter()
            .flat_map(|v| v.textures.iter().flatten())
            .map(crate::stats::bytes)
            .sum()
    }

    /// Forgets the history of every view, as after a cut to another place.
    pub fn clear_history(&mut self) {
        for state in &mut self.views {
            state.index = 0;
            state.previous = None;
        }
    }

    /// Writes level 0 of a target of a view, which passes read: for the scene's inputs, and tests.
    pub fn write(&self, gpu: &Gpu, view: usize, name: &str, pixels: &[[f32; 4]]) {
        let target = self.target(name);
        let texture = &self.views[view].textures[target][0];
        upload(gpu, texture, self.plan.targets[target].format, pixels);
    }

    /// Level `level` of a target of a view, as the passes of the last frame left it.
    ///
    /// # Errors
    /// If the graphics card stopped working.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(
        &self,
        gpu: &Gpu,
        view: usize,
        name: &str,
        level: u32,
    ) -> Result<Vec<[f32; 4]>, Error> {
        let format = self.plan.targets[self.target(name)].format;
        let texture = self.output(view, name);
        read(gpu, texture, format, level)
    }
}

fn array(v: Vec3) -> [f32; 3] {
    [v.x, v.y, v.z]
}

fn slot(slot: Slot, parity: usize) -> usize {
    match slot {
        Slot::Fixed(i) => i,
        Slot::Parity(before) => parity ^ usize::from(before),
    }
}

fn bytes_of(format: Format, pixels: &[[f32; 4]]) -> Vec<u8> {
    match format {
        Format::Color => pixels
            .iter()
            .flatten()
            .flat_map(|v| half_from(*v).to_le_bytes())
            .collect(),
        Format::Precise => pixels.iter().flat_map(|p| p[0].to_le_bytes()).collect(),
    }
}

fn pixel_bytes(format: Format) -> u32 {
    match format {
        Format::Color => 8,
        Format::Precise => 4,
    }
}

fn upload(gpu: &Gpu, texture: &wgpu::Texture, format: Format, pixels: &[[f32; 4]]) {
    let size = texture.size();
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &bytes_of(format, pixels),
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size.width * pixel_bytes(format)),
            rows_per_image: Some(size.height),
        },
        size,
    );
}

#[cfg(not(target_arch = "wasm32"))]
fn read(
    gpu: &Gpu,
    texture: &wgpu::Texture,
    format: Format,
    level: u32,
) -> Result<Vec<[f32; 4]>, Error> {
    let [width, height] = [texture.width(), texture.height()].map(|s| (s >> level).max(1));
    let row = width * pixel_bytes(format);
    let padded = row.next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("post read"),
        size: u64::from(padded) * u64::from(height),
        usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: level,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: None,
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait()?;
    let bytes = buffer
        .get_mapped_range(..)
        .map_err(|e| Error::new(format!("can't read the target back: {e}")))?;
    let pixels = bytes.chunks(padded as usize).flat_map(|r| {
        r[..row as usize]
            .chunks(pixel_bytes(format) as usize)
            .map(|p| match format {
                Format::Color => {
                    std::array::from_fn(|i| f32_from(u16::from_le_bytes([p[2 * i], p[2 * i + 1]])))
                }
                Format::Precise => [f32::from_le_bytes([p[0], p[1], p[2], p[3]]), 0.0, 0.0, 1.0],
            })
    });
    Ok(pixels.collect())
}

/// To 16 bits, rounded to the nearest. Large numbers become infinite, tiny ones zero.
pub(crate) fn half_from(x: f32) -> u16 {
    let bits = x.to_bits();
    let sign = u16::try_from((bits >> 16) & 0x8000).expect("one bit");
    let exponent = i32::try_from((bits >> 23) & 0xff).expect("eight bits") - 127 + 15;
    let mantissa = bits & 0x7f_ffff;
    if x.is_nan() {
        return 0x7e00;
    }
    if exponent >= 31 {
        return sign | 0x7c00;
    }
    if exponent <= 0 {
        if exponent < -10 {
            return sign;
        }
        let m = (mantissa | 0x80_0000) >> (14 - exponent);
        let round = ((mantissa | 0x80_0000) >> (13 - exponent)) & 1;
        return sign | u16::try_from(m + round).expect("ten bits");
    }
    let half = (u32::try_from(exponent).expect("positive") << 10) | (mantissa >> 13);
    // A carry into the exponent is still right.
    sign | u16::try_from(half + ((mantissa >> 12) & 1)).unwrap_or(0x7c00)
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn f32_from(h: u16) -> f32 {
    let sign = if h & 0x8000 == 0 { 1.0 } else { -1.0 };
    let exponent = i32::from((h >> 10) & 0x1f);
    let mantissa = f32::from(h & 0x3ff);
    sign * match exponent {
        0 => mantissa * 2f32.powi(-24),
        31 if mantissa == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + mantissa / 1024.0) * 2f32.powi(e - 15),
    }
}
