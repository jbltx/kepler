//! An effect on the graphics card: particles in a storage buffer, stepped by the compute shader of
//! [`shader::simulate`], sorted back to front when they blend by alpha, and drawn as billboards.

use crate::Effect;
use crate::shader;
use crate::sim::{Particle, STEP, due};
use crate::sort::passes;
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use kepler_render::{Frame, Gpu, View};
use wgpu::util::DeviceExt;

/// Steps in one submission. Each has its own uniforms, at an offset that any card accepts.
const STEPS: u32 = 16;
const ALIGN: u64 = 256;
const GROUP: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Step {
    time: f32,
    count: u32,
    first: u32,
    capacity: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Camera {
    matrix: [[f32; 4]; 4],
    right: [f32; 4],
    up: [f32; 4],
    eye: [f32; 4],
    time: f32,
    capacity: u32,
    sorted: u32,
    pad: u32,
}

/// An effect that the graphics card runs and draws.
pub struct Particles {
    effect: Effect,
    particles: wgpu::Buffer,
    free: wgpu::Buffer,
    counters: wgpu::Buffer,
    steps: wgpu::Buffer,
    camera: wgpu::Buffer,
    simulate: wgpu::BindGroup,
    update: wgpu::ComputePipeline,
    spawn: wgpu::ComputePipeline,
    settle: wgpu::ComputePipeline,
    sorting: Option<Sorting>,
    draw: wgpu::RenderPipeline,
    draw_group: wgpu::BindGroup,
    /// Steps done, and particles asked for so far.
    step: u32,
    spawned: u32,
}

struct Sorting {
    order: wgpu::Buffer,
    /// The number of items, a power of two.
    size: u32,
    group: wgpu::BindGroup,
    keys: wgpu::ComputePipeline,
    sort: wgpu::ComputePipeline,
    passes: u32,
}

fn storage(
    binding: u32,
    read_only: bool,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn uniform(
    binding: u32,
    dynamic: bool,
    visibility: wgpu::ShaderStages,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: dynamic,
            min_binding_size: None,
        },
        count: None,
    }
}

fn entry(binding: u32, buffer: &wgpu::Buffer, size: Option<u64>) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: 0,
            size: size.and_then(wgpu::BufferSize::new),
        }),
    }
}

fn compute(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    module: &wgpu::ShaderModule,
    entry_point: &str,
) -> wgpu::ComputePipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(entry_point),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some(entry_point),
        layout: Some(&layout),
        module,
        entry_point: Some(entry_point),
        compilation_options: Default::default(),
        cache: None,
    })
}

fn module(device: &wgpu::Device, label: &str, source: String) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    })
}

fn groups(count: u32) -> u32 {
    count.div_ceil(GROUP)
}

impl Particles {
    /// Ready to run `effect` from its start, drawing into frames of `format`.
    #[must_use]
    pub fn new(gpu: &Gpu, effect: &Effect, format: wgpu::TextureFormat) -> Self {
        let device = gpu.device();
        let capacity = effect.capacity;
        let usage = wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC;
        let particles = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles"),
            size: u64::from(capacity) * size_of::<Particle>() as u64,
            usage,
            mapped_at_creation: false,
        });
        let free = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("free particles"),
            size: u64::from(capacity) * 4,
            usage,
            mapped_at_creation: false,
        });
        let counters = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle counters"),
            size: 8,
            usage,
            mapped_at_creation: false,
        });
        let steps = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle steps"),
            size: ALIGN * u64::from(STEPS),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let camera = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle camera"),
            size: size_of::<Camera>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let compute_stage = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particle steps"),
            entries: &[
                storage(0, false, compute_stage),
                storage(1, false, compute_stage),
                storage(2, false, compute_stage),
                uniform(3, true, compute_stage),
            ],
        });
        let simulate = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particle steps"),
            layout: &layout,
            entries: &[
                entry(0, &particles, None),
                entry(1, &free, None),
                entry(2, &counters, None),
                entry(3, &steps, Some(size_of::<Step>() as u64)),
            ],
        });
        let source = module(device, &effect.name, shader::simulate(effect));
        let update = compute(device, &layout, &source, "update");
        let spawn = compute(device, &layout, &source, "spawn");
        let settle = compute(device, &layout, &source, "settle");
        let sorting = effect
            .render
            .sort
            .then(|| Sorting::new(gpu, &particles, &camera, capacity));
        // An order of one item when nothing sorts, as the binding can't be empty.
        let unsorted;
        let order = match &sorting {
            Some(s) => &s.order,
            None => {
                unsorted = device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("particle order"),
                    size: 8,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                &unsorted
            }
        };
        let both = wgpu::ShaderStages::VERTEX;
        let draw_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("billboards"),
            entries: &[
                storage(0, true, both),
                storage(1, true, both),
                uniform(2, false, both),
            ],
        });
        let draw_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("billboards"),
            layout: &draw_layout,
            entries: &[
                entry(0, &particles, None),
                entry(1, order, None),
                entry(2, &camera, None),
            ],
        });
        let draw = billboards(device, effect, &draw_layout, format);
        let mut this = Self {
            effect: effect.clone(),
            particles,
            free,
            counters,
            steps,
            camera,
            simulate,
            update,
            spawn,
            settle,
            sorting,
            draw,
            draw_group,
            step: 0,
            spawned: 0,
        };
        this.restart(gpu);
        this
    }

    /// From the start again: nothing lives, and the same particles will come.
    pub fn restart(&mut self, gpu: &Gpu) {
        let queue = gpu.queue();
        let capacity = self.effect.capacity;
        let dead = vec![Particle::default(); capacity as usize];
        queue.write_buffer(&self.particles, 0, bytemuck::cast_slice(&dead));
        let free: Vec<u32> = (0..capacity).rev().collect();
        queue.write_buffer(&self.free, 0, bytemuck::cast_slice(&free));
        queue.write_buffer(&self.counters, 0, bytemuck::cast_slice(&[capacity, 0]));
        self.step = 0;
        self.spawned = 0;
    }

    /// Seconds since the start, in whole steps.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Steps of an effect.
    pub fn time(&self) -> f32 {
        self.step as f32 * STEP
    }

    #[must_use]
    pub fn effect(&self) -> &Effect {
        &self.effect
    }

    /// Runs the whole steps up to `time` seconds since the start. An earlier time starts again.
    pub fn run_to(&mut self, gpu: &Gpu, time: f32) {
        if time < self.time() {
            self.restart(gpu);
        }
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // At least 0.
        // A little over, so that a time of whole steps gives them all despite rounding.
        let due = (time.max(0.0) / STEP + 1e-3) as u32;
        let mut steps = due.saturating_sub(self.step);
        while steps > 0 {
            let n = steps.min(STEPS);
            self.steps(gpu, n);
            steps -= n;
        }
    }

    /// Runs `n` steps, at most [`STEPS`], in one submission.
    fn steps(&mut self, gpu: &Gpu, n: u32) {
        let capacity = self.effect.capacity;
        let mut data = vec![0u8; (ALIGN * u64::from(n)) as usize];
        let mut counts = vec![];
        for i in 0..n {
            let count = due(&self.effect, self.step);
            let step = Step {
                time: self.time(),
                // All of them, so that those beyond the free places count as dropped.
                count,
                first: self.spawned,
                capacity,
            };
            let at = (ALIGN * u64::from(i)) as usize;
            data[at..at + size_of::<Step>()].copy_from_slice(bytemuck::bytes_of(&step));
            counts.push(step.count);
            self.spawned = self.spawned.wrapping_add(count);
            self.step += 1;
        }
        gpu.queue().write_buffer(&self.steps, 0, &data);
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            for (i, count) in (0..n).zip(counts) {
                #[allow(clippy::cast_possible_truncation)] // Below 4 KiB.
                pass.set_bind_group(0, &self.simulate, &[(ALIGN * u64::from(i)) as u32]);
                pass.set_pipeline(&self.update);
                pass.dispatch_workgroups(groups(capacity), 1, 1);
                if count > 0 {
                    pass.set_pipeline(&self.spawn);
                    // No more than the capacity can find a place.
                    pass.dispatch_workgroups(groups(count.min(capacity)), 1, 1);
                    pass.set_pipeline(&self.settle);
                    pass.dispatch_workgroups(1, 1, 1);
                }
            }
        }
        gpu.queue().submit([encoder.finish()]);
    }

    /// Draws the particles over what `frame` has, as `view` sees them.
    pub fn draw(&self, gpu: &Gpu, frame: &Frame, view: &View) {
        let [width, height] = frame.size();
        #[allow(clippy::cast_precision_loss)] // Pixels.
        let aspect = width.max(1) as f32 / height.max(1) as f32;
        let back = (view.eye - view.target).normalized().unwrap_or(Vec3::Z);
        let right = Vec3::Y.cross(back).normalized().unwrap_or(Vec3::X);
        let up = back.cross(right);
        let camera = Camera {
            matrix: view.matrix(aspect),
            right: [right.x, right.y, right.z, 0.0],
            up: [up.x, up.y, up.z, 0.0],
            eye: [view.eye.x, view.eye.y, view.eye.z, 1.0],
            time: self.time(),
            capacity: self.effect.capacity,
            sorted: u32::from(self.sorting.is_some()),
            pad: 0,
        };
        gpu.queue()
            .write_buffer(&self.camera, 0, bytemuck::bytes_of(&camera));
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        if let Some(sorting) = &self.sorting {
            sorting.run(&mut encoder);
        }
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("billboards"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: frame.view(),
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.draw);
            pass.set_bind_group(0, &self.draw_group, &[]);
            pass.draw(0..6, 0..self.effect.capacity);
        }
        gpu.queue().submit([encoder.finish()]);
    }

    /// The particles and how many were dropped, read back from the graphics card. A browser can't
    /// wait for it.
    ///
    /// # Errors
    /// If the graphics card stopped working.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn read(&self, gpu: &Gpu) -> Result<(Vec<Particle>, u32), String> {
        let device = gpu.device();
        let size = self.particles.size();
        let copy = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particles copy"),
            size: size + 8,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&self.particles, 0, &copy, 0, size);
        encoder.copy_buffer_to_buffer(&self.counters, 0, &copy, size, 8);
        gpu.queue().submit([encoder.finish()]);
        copy.map_async(wgpu::MapMode::Read, .., |_| ());
        gpu.wait().map_err(|e| e.to_string())?;
        let bytes = copy
            .get_mapped_range(..)
            .map_err(|e| format!("can't read the particles back: {e}"))?
            .to_vec();
        let (particles, counters) = bytes.split_at(size as usize);
        let particles = bytemuck::pod_collect_to_vec(particles);
        let counters: Vec<u32> = bytemuck::pod_collect_to_vec(counters);
        Ok((particles, counters[1]))
    }
}

impl Sorting {
    fn new(gpu: &Gpu, particles: &wgpu::Buffer, camera: &wgpu::Buffer, capacity: u32) -> Self {
        let device = gpu.device();
        let size = capacity.next_power_of_two();
        let order = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("particle order"),
            size: u64::from(size) * 8,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let list = passes(size);
        let mut data = vec![0u8; (ALIGN as usize) * list.len().max(1)];
        for (i, pass) in list.iter().enumerate() {
            let at = i * ALIGN as usize;
            data[at..at + 8].copy_from_slice(bytemuck::cast_slice(pass));
        }
        let pass_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("sort passes"),
            contents: &data,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        let stage = wgpu::ShaderStages::COMPUTE;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("particle sort"),
            entries: &[
                storage(0, true, stage),
                storage(1, false, stage),
                uniform(2, false, stage),
                uniform(3, true, stage),
            ],
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("particle sort"),
            layout: &layout,
            entries: &[
                entry(0, particles, None),
                entry(1, &order, None),
                entry(2, camera, None),
                entry(3, &pass_buffer, Some(8)),
            ],
        });
        let source = module(device, "particle sort", shader::sort());
        #[allow(clippy::cast_possible_truncation)] // 210 at most.
        let passes = list.len() as u32;
        Self {
            order,
            size,
            group,
            keys: compute(device, &layout, &source, "keys"),
            sort: compute(device, &layout, &source, "sort"),
            passes,
        }
    }

    fn run(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("particle sort"),
            timestamp_writes: None,
        });
        pass.set_bind_group(0, &self.group, &[0]);
        pass.set_pipeline(&self.keys);
        pass.dispatch_workgroups(groups(self.size), 1, 1);
        pass.set_pipeline(&self.sort);
        for i in 0..self.passes {
            #[allow(clippy::cast_possible_truncation)] // Below 64 KiB.
            pass.set_bind_group(0, &self.group, &[(ALIGN * u64::from(i)) as u32]);
            pass.dispatch_workgroups(groups(self.size), 1, 1);
        }
    }
}

fn billboards(
    device: &wgpu::Device,
    effect: &Effect,
    layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let source = module(device, "billboards", shader::draw(effect));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("billboards"),
        bind_group_layouts: &[Some(layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("billboards"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &source,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &source,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(shader::blend(effect.render.blend)),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}
