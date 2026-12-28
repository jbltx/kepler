//! Flat quads over the picture, for the screens of a game: boxes, bars and glyphs.
//!
//! The glyphs come from an atlas of one channel, which says how much of each pixel they cover.
//! Whoever lays out the text fills it, with [`Overlay::resize_atlas`] and [`Overlay::write_atlas`].

use crate::{Frame, Gpu};
use bytemuck::{Pod, Zeroable};
use wgpu::{BufferUsages, ShaderStages, TextureFormat, TextureUsages};

/// The atlas until somebody needs another size.
const FIRST_ATLAS: [u32; 2] = [256, 256];

/// A rectangle on the frame.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Quad {
    /// Left, top, right and bottom, in pixels from the top left of the frame.
    pub rect: [f32; 4],
    /// The same corners in the atlas, from 0 to 1. [`Quad::SOLID`] paints the whole quad.
    pub uv: [f32; 4],
    /// sRGB, and how opaque.
    pub color: [u8; 4],
}

impl Quad {
    pub const SOLID: [f32; 4] = [-1.0; 4];

    /// Of one color.
    #[must_use]
    pub fn solid(rect: [f32; 4], color: [u8; 4]) -> Self {
        Self {
            rect,
            uv: Self::SOLID,
            color,
        }
    }
}

/// As in the shader, where a `vec2f` starts at a multiple of 8 bytes.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    size: [f32; 2],
    padding: [f32; 2],
}

pub struct Overlay {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    atlas: wgpu::Texture,
    group: wgpu::BindGroup,
    quads: wgpu::Buffer,
}

impl Overlay {
    /// `format` is that of the frames, as for a [`Renderer`](crate::Renderer).
    #[must_use]
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let device = &gpu.device;
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty,
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("overlay"),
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
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                ),
                entry(
                    2,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                ),
            ],
        });
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("overlay"),
            size: size_of::<Globals>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("atlas"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let atlas = atlas(device, FIRST_ATLAS);
        let group = bind(device, &layout, &globals, &atlas, &sampler);
        Self {
            pipeline: pipeline(device, &layout, format),
            layout,
            globals,
            sampler,
            atlas,
            group,
            quads: quad_buffer(device, 256),
        }
    }

    #[must_use]
    pub fn atlas_size(&self) -> [u32; 2] {
        [self.atlas.width(), self.atlas.height()]
    }

    /// A new, empty atlas.
    ///
    /// # Panics
    /// If a side is zero, or larger than the graphics card can do. All can do 2048.
    pub fn resize_atlas(&mut self, gpu: &Gpu, size: [u32; 2]) {
        self.atlas = atlas(&gpu.device, size);
        self.group = bind(
            &gpu.device,
            &self.layout,
            &self.globals,
            &self.atlas,
            &self.sampler,
        );
    }

    /// Writes a rectangle of the atlas: `size[0]` bytes for each of `size[1]` rows.
    ///
    /// # Panics
    /// If `pixels` has another length. A rectangle outside of the atlas is an error of wgpu.
    pub fn write_atlas(&self, gpu: &Gpu, at: [u32; 2], size: [u32; 2], pixels: &[u8]) {
        assert_eq!(pixels.len() as u64, u64::from(size[0]) * u64::from(size[1]));
        if size.contains(&0) {
            return;
        }
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: at[0],
                    y: at[1],
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(size[0]),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
        );
    }

    /// Draws `quads` over what the frame has, in their order: a later one covers an earlier one.
    #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, quads: &[Quad]) {
        // A browser warns about a draw of nothing.
        if quads.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(quads);
        if bytes.len() as u64 > self.quads.size() {
            self.quads = quad_buffer(&gpu.device, quads.len().next_power_of_two());
        }
        gpu.queue.write_buffer(&self.quads, 0, bytes);
        let globals = Globals {
            size: frame.size.map(|side| side as f32),
            padding: [0.0; 2],
        };
        gpu.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("overlay"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &frame.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.group, &[]);
            pass.set_vertex_buffer(0, self.quads.slice(..));
            let count = u32::try_from(quads.len()).expect("fewer quads than memory holds");
            pass.draw(0..4, 0..count);
        }
        gpu.queue.submit([encoder.finish()]);
    }
}

fn atlas(device: &wgpu::Device, [width, height]: [u32; 2]) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("atlas"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TextureFormat::R8Unorm,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        view_formats: &[],
        texture_binding_view_dimension: None,
    })
}

fn bind(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    atlas: &wgpu::Texture,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    let view = atlas.create_view(&Default::default());
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("overlay"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

fn quad_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("quads"),
        size: (count * size_of::<Quad>()) as u64,
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

const QUAD_BUFFER: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: size_of::<Quad>() as u64,
    step_mode: wgpu::VertexStepMode::Instance,
    attributes: &wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4, 2 => Unorm8x4],
};

fn pipeline(
    device: &wgpu::Device,
    group: &wgpu::BindGroupLayout,
    format: TextureFormat,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("overlay"),
        bind_group_layouts: &[Some(group)],
        immediate_size: 0,
    });
    let shader = device.create_shader_module(wgpu::include_wgsl!("overlay.wgsl"));
    let targets = [Some(wgpu::ColorTargetState {
        format,
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("overlay"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(QUAD_BUFFER)],
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleStrip,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;
    use wgpu::naga;

    const SOURCE: &str = include_str!("overlay.wgsl");

    fn shader() -> naga::Module {
        naga::front::wgsl::parse_str(SOURCE)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SOURCE)))
    }

    /// wgpu checks each call, also on a device that draws nothing.
    #[test]
    fn the_calls_to_wgpu_are_valid() {
        let gpu = Gpu::noop();
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        let mut overlay = Overlay::new(&gpu, crate::Canvas::FORMAT);
        assert_eq!(overlay.atlas_size(), FIRST_ATLAS);
        overlay.resize_atlas(&gpu, [16, 8]);
        assert_eq!(overlay.atlas_size(), [16, 8]);
        overlay.write_atlas(&gpu, [2, 1], [3, 2], &[255; 6]);
        overlay.write_atlas(&gpu, [0, 0], [0, 4], &[]);
        let glyph = Quad {
            rect: [0.0, 0.0, 8.0, 8.0],
            uv: [0.0, 0.0, 0.5, 1.0],
            color: [255; 4],
        };
        let solid = Quad::solid([1.0, 2.0, 3.0, 4.0], [1, 2, 3, 4]);
        assert_eq!(solid.uv, Quad::SOLID);
        // More than there was room for.
        overlay.draw(&gpu, &canvas.frame(), &vec![glyph; 1000]);
        overlay.draw(&gpu, &canvas.frame(), &[solid]);
        overlay.draw(&gpu, &canvas.frame(), &[]);
    }

    #[test]
    #[should_panic(expected = "assertion `left == right` failed")]
    fn pixels_of_another_size_are_refused() {
        let gpu = Gpu::noop();
        Overlay::new(&gpu, crate::Canvas::FORMAT).write_atlas(&gpu, [0, 0], [2, 2], &[0; 3]);
    }

    #[test]
    fn the_shader_is_valid() {
        let module = shader();
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SOURCE)));
    }

    #[test]
    fn the_shader_finds_the_parts_of_a_quad() {
        let offsets: Vec<_> = QUAD_BUFFER
            .attributes
            .iter()
            .map(|a| a.offset as usize)
            .collect();
        assert_eq!(
            offsets,
            [
                offset_of!(Quad, rect),
                offset_of!(Quad, uv),
                offset_of!(Quad, color)
            ]
        );
        let module = shader();
        let ty = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Input"))
            .unwrap()
            .1;
        let naga::TypeInner::Struct { members, .. } = &ty.inner else {
            panic!();
        };
        let locations: Vec<_> = members
            .iter()
            .filter_map(|m| match m.binding {
                Some(naga::Binding::Location { location, .. }) => Some(location),
                _ => None,
            })
            .collect();
        let given: Vec<_> = QUAD_BUFFER
            .attributes
            .iter()
            .map(|a| a.shader_location)
            .collect();
        assert_eq!(locations, given);
        let globals = module
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("Globals"))
            .unwrap()
            .1;
        let naga::TypeInner::Struct { span, .. } = globals.inner else {
            panic!();
        };
        assert_eq!(span as usize, size_of::<Globals>());
    }
}
