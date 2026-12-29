//! Puts the pictures of several views side by side on a frame. The renderer draws one view per
//! frame, so each view draws into a canvas of its own first.

use kepler_render::{Canvas, Frame, Gpu};
use wgpu::TextureFormat;

const SHADER: &str = "
@group(0) @binding(0) var picture: texture_2d<f32>;
@group(0) @binding(1) var pick: sampler;

struct Varying {
    @builtin(position) position: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vertex(@builtin(vertex_index) i: u32) -> Varying {
    let corner = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: Varying;
    out.position = vec4f(corner * vec2f(2.0, -2.0) + vec2f(-1.0, 1.0), 0.0, 1.0);
    out.uv = corner;
    return out;
}

@fragment
fn fragment(in: Varying) -> @location(0) vec4f {
    return textureSampleLevel(picture, pick, in.uv, 0.0);
}
";

pub struct Compose {
    pipeline: wgpu::RenderPipeline,
    sampler: wgpu::Sampler,
}

impl Compose {
    /// `format` is that of the frames. It copies bytes, sRGB as they are.
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let device = gpu.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("compose"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("compose"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vertex"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fragment"),
                compilation_options: Default::default(),
                targets: &[Some(format.remove_srgb_suffix().into())],
            }),
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            multiview_mask: None,
            cache: None,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("compose"),
            ..Default::default()
        });
        Self { pipeline, sampler }
    }

    /// Each of `pictures` in a column of the frame, from the left, as wide as the frame divided by
    /// their number.
    #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
    pub fn draw(&self, gpu: &Gpu, frame: &Frame, pictures: &[Canvas]) {
        let [width, height] = frame.size().map(|n| n as f32);
        let column = width / pictures.len().max(1) as f32;
        self.run(gpu, frame, pictures.iter(), |i, pass| {
            pass.set_viewport(column * i as f32, 0.0, column, height, 0.0, 1.0);
        });
    }

    /// `left` on the left of `at`, from 0 at the left edge to 1 at the right, and `right` on the
    /// right of it. Both are as large as the frame.
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // A frame is never 2^24 pixels wide.
    pub fn split(&self, gpu: &Gpu, frame: &Frame, left: &Canvas, right: &Canvas, at: f32) {
        let [width, height] = frame.size();
        let x = ((at.clamp(0.0, 1.0) * width as f32) as u32).min(width.saturating_sub(1));
        self.run(gpu, frame, [left, right].into_iter(), |i, pass| {
            if i == 1 {
                pass.set_scissor_rect(x, 0, width - x, height);
            }
        });
    }

    /// Draws each of `pictures` over the whole frame, after `place` says where.
    fn run<'a>(
        &self,
        gpu: &Gpu,
        frame: &Frame,
        pictures: impl Iterator<Item = &'a Canvas>,
        place: impl Fn(usize, &mut wgpu::RenderPass<'_>),
    ) {
        let device = gpu.device();
        let target = frame.plain_view();
        let layout = self.pipeline.get_bind_group_layout(0);
        let groups: Vec<_> = pictures
            .map(|canvas| {
                let view = canvas.frame().plain_view();
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("compose"),
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                    ],
                })
            })
            .collect();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("compose"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            for (i, group) in groups.iter().enumerate() {
                place(i, &mut pass);
                pass.set_bind_group(0, group, &[]);
                pass.draw(0..3, 0..1);
            }
        }
        gpu.queue().submit([encoder.finish()]);
    }
}
