//! Flat quads over the picture, for the screens of a game: boxes, bars and glyphs.
//!
//! The glyphs come from an atlas of one channel, which says how much of each pixel they cover.
//! Whoever lays out the text fills it, with [`Overlay::resize_atlas`] and [`Overlay::write_atlas`].
//!
//! A frame asks the graphics card for as little as it can: the writes to the atlas go up together,
//! quads and sizes only when they change, and a [`Batch`] draws several overlays with one submit. On macOS each submit and each upload costs
//! Metal objects, and a text that changes 4 times a second made them pile up (#817).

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

/// What an overlay asked the graphics card for since it was made. Each is an object of the card's
/// driver, or a staging buffer in wgpu, so a frame that changes nothing should add none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// Buffers: for the sizes, and for the quads each time they need more room.
    pub buffers: u32,
    /// Atlases.
    pub textures: u32,
    pub bind_groups: u32,
    /// Writes to a buffer or the atlas.
    pub uploads: u32,
    /// Command buffers that [`Overlay::draw`] submitted. [`Batch::submit`] says when it does.
    pub submits: u32,
}

impl std::ops::AddAssign for Made {
    fn add_assign(&mut self, other: Self) {
        self.buffers += other.buffers;
        self.textures += other.textures;
        self.bind_groups += other.bind_groups;
        self.uploads += other.uploads;
        self.submits += other.submits;
    }
}

pub struct Overlay {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    globals: wgpu::Buffer,
    sampler: wgpu::Sampler,
    atlas: wgpu::Texture,
    group: wgpu::BindGroup,
    quads: wgpu::Buffer,
    /// What the atlas holds, on this side. The writes of a frame go up as one rectangle.
    pixels: Vec<u8>,
    /// Left, top, right and bottom of what changed in `pixels` since the last upload.
    dirty: Option<[u32; 4]>,
    /// The quads and frame size that the card has, so that an unchanged frame uploads nothing.
    uploaded: Vec<Quad>,
    frame_size: Option<[u32; 2]>,
    made: Made,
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
            pixels: vec![0; area(FIRST_ATLAS)],
            dirty: None,
            uploaded: vec![],
            frame_size: None,
            made: Made {
                buffers: 2,
                textures: 1,
                bind_groups: 1,
                ..Made::default()
            },
        }
    }

    /// What it asked the graphics card for, so far.
    #[must_use]
    pub fn made(&self) -> Made {
        self.made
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
        self.made.textures += 1;
        self.made.bind_groups += 1;
        // A new texture is zeroed.
        self.pixels.clear();
        self.pixels.resize(area(size), 0);
        self.dirty = None;
    }

    /// Writes a rectangle of the atlas: `size[0]` bytes for each of `size[1]` rows. It goes to the
    /// graphics card with the next draw, together with the other writes before it.
    ///
    /// # Panics
    /// If `pixels` has another length, or the rectangle doesn't fit in the atlas.
    pub fn write_atlas(&mut self, _gpu: &Gpu, at: [u32; 2], size: [u32; 2], pixels: &[u8]) {
        assert_eq!(pixels.len() as u64, u64::from(size[0]) * u64::from(size[1]));
        if size.contains(&0) {
            return;
        }
        let [width, height] = self.atlas_size();
        let end = [at[0] + size[0], at[1] + size[1]];
        assert!(
            end[0] <= width && end[1] <= height,
            "{size:?} at {at:?} is outside of an atlas of {width} by {height}"
        );
        let (width, row) = (width as usize, size[0] as usize);
        for (y, line) in (at[1] as usize..).zip(pixels.chunks_exact(row)) {
            let start = y * width + at[0] as usize;
            self.pixels[start..start + row].copy_from_slice(line);
        }
        self.dirty = Some(match self.dirty {
            None => [at[0], at[1], end[0], end[1]],
            Some([left, top, right, bottom]) => [
                left.min(at[0]),
                top.min(at[1]),
                right.max(end[0]),
                bottom.max(end[1]),
            ],
        });
    }

    /// Sends what changed in the atlas, as one rectangle.
    fn upload_atlas(&mut self, gpu: &Gpu) {
        let Some([left, top, right, bottom]) = self.dirty.take() else {
            return;
        };
        let width = self.atlas.width();
        let start = top as usize * width as usize + left as usize;
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &self.atlas,
                mip_level: 0,
                origin: wgpu::Origin3d {
                    x: left,
                    y: top,
                    z: 0,
                },
                aspect: wgpu::TextureAspect::All,
            },
            &self.pixels[start..],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width),
                rows_per_image: None,
            },
            wgpu::Extent3d {
                width: right - left,
                height: bottom - top,
                depth_or_array_layers: 1,
            },
        );
        self.made.uploads += 1;
    }

    /// Draws `quads` over what the frame has, in their order: a later one covers an earlier one.
    /// It submits on its own. To draw several overlays with one submit, use a [`Batch`].
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, quads: &[Quad]) {
        let mut batch = Batch::new(gpu, frame);
        batch.draw(self, quads);
        if batch.submit() {
            self.made.submits += 1;
        }
    }

    /// Records the draw of `quads` into `encoder`. Once per overlay and submit: the buffers are
    /// written before the submit, so a second one would win.
    #[allow(clippy::cast_precision_loss)] // A frame is never 2^24 pixels wide.
    fn encode(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        frame: &Frame,
        quads: &[Quad],
    ) {
        self.upload_atlas(gpu);
        if self.uploaded != quads {
            let bytes: &[u8] = bytemuck::cast_slice(quads);
            if bytes.len() as u64 > self.quads.size() {
                self.quads = quad_buffer(&gpu.device, quads.len().next_power_of_two());
                self.made.buffers += 1;
            }
            gpu.queue.write_buffer(&self.quads, 0, bytes);
            self.made.uploads += 1;
            self.uploaded.clear();
            self.uploaded.extend_from_slice(quads);
        }
        if self.frame_size != Some(frame.size) {
            let globals = Globals {
                size: frame.size.map(|side| side as f32),
                padding: [0.0; 2],
            };
            gpu.queue
                .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
            self.made.uploads += 1;
            self.frame_size = Some(frame.size);
        }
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
    }
}

/// Overlays drawn over one frame with one submit, in the order of their draws.
pub struct Batch<'a> {
    gpu: &'a Gpu,
    frame: &'a Frame,
    /// Made with the first draw that has quads.
    encoder: Option<wgpu::CommandEncoder>,
    /// The overlays drawn so far, as their addresses, to catch one drawn twice.
    drawn: Vec<*const Overlay>,
}

impl<'a> Batch<'a> {
    #[must_use]
    pub fn new(gpu: &'a Gpu, frame: &'a Frame) -> Self {
        Self {
            gpu,
            frame,
            encoder: None,
            drawn: vec![],
        }
    }

    /// Draws `quads` over what the frame has, and over the overlays drawn before.
    ///
    /// # Panics
    /// If `overlay` was drawn in this batch already: it has one buffer for its quads, and the
    /// second draw would replace the first.
    pub fn draw(&mut self, overlay: &mut Overlay, quads: &[Quad]) {
        // A browser warns about a draw of nothing.
        if quads.is_empty() {
            return;
        }
        let address: *const Overlay = overlay;
        assert!(
            !self.drawn.contains(&address),
            "an overlay is drawn once per batch"
        );
        self.drawn.push(address);
        let gpu = self.gpu;
        let encoder = self
            .encoder
            .get_or_insert_with(|| gpu.device.create_command_encoder(&Default::default()));
        overlay.encode(gpu, encoder, self.frame, quads);
    }

    /// Submits what was drawn, if anything was. Says whether it submitted.
    pub fn submit(self) -> bool {
        let Some(encoder) = self.encoder else {
            return false;
        };
        self.gpu.queue.submit([encoder.finish()]);
        true
    }
}

fn area([width, height]: [u32; 2]) -> usize {
    width as usize * height as usize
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

    /// A text that changes on every frame: each frame uploads the quads and one rectangle of the
    /// atlas, however many glyphs it wrote, and asks for no new buffer, texture or submit.
    #[test]
    fn a_frame_asks_the_card_for_little_and_for_nothing_new() {
        let gpu = Gpu::noop();
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        let mut overlay = Overlay::new(&gpu, crate::Canvas::FORMAT);
        let start = overlay.made();
        assert_eq!(start.submits, 0);
        let frames = 1000;
        for frame in 0..frames {
            // Five glyphs in new places, as a changing number would.
            for glyph in 0..5 {
                let at = [(frame * 7 + glyph * 11) % 248, (frame * 3) % 248];
                overlay.write_atlas(&gpu, at, [8, 8], &[200; 64]);
            }
            #[allow(clippy::cast_precision_loss)]
            let glyph = Quad::solid([frame as f32, 0.0, 8.0, 8.0], [255; 4]);
            let frame = canvas.frame();
            let mut batch = Batch::new(&gpu, &frame);
            batch.draw(&mut overlay, &[glyph]);
            assert!(batch.submit());
        }
        let made = overlay.made();
        // The quads and the atlas each frame, and the size of the frame once.
        assert_eq!(made.uploads, 2 * frames + 1);
        assert_eq!(made.buffers, start.buffers);
        assert_eq!(made.textures, start.textures);
        assert_eq!(made.bind_groups, start.bind_groups);
        assert_eq!(made.submits, 0);
        // A frame like the one before uploads nothing.
        let glyph = Quad::solid([999.0, 0.0, 8.0, 8.0], [255; 4]);
        overlay.draw(&gpu, &canvas.frame(), &[glyph]);
        assert_eq!(overlay.made().uploads, made.uploads);
        assert_eq!(overlay.made().submits, 1);
    }

    /// The writes of a frame land where they were written, also after the atlas got a new size.
    #[test]
    fn the_writes_of_a_frame_go_up_as_one_rectangle() {
        let gpu = Gpu::noop();
        let mut overlay = Overlay::new(&gpu, crate::Canvas::FORMAT);
        overlay.resize_atlas(&gpu, [8, 4]);
        overlay.write_atlas(&gpu, [1, 0], [2, 1], &[1, 2]);
        overlay.write_atlas(&gpu, [5, 2], [1, 2], &[3, 4]);
        assert_eq!(overlay.dirty, Some([1, 0, 6, 4]));
        #[rustfmt::skip]
        assert_eq!(overlay.pixels, [
            0, 1, 2, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 0, 0, 0,
            0, 0, 0, 0, 0, 3, 0, 0,
            0, 0, 0, 0, 0, 4, 0, 0,
        ]);
        overlay.upload_atlas(&gpu);
        assert_eq!(overlay.dirty, None);
        assert_eq!(overlay.made().uploads, 1);
        overlay.resize_atlas(&gpu, [2, 2]);
        assert_eq!(overlay.pixels, [0; 4]);
        assert_eq!(overlay.made().textures, 3);
    }

    #[test]
    fn a_batch_submits_once_and_only_if_it_draws() {
        let gpu = Gpu::noop();
        let canvas = crate::Canvas::new(&gpu, [16, 16]);
        let frame = canvas.frame();
        let (mut a, mut b) = (
            Overlay::new(&gpu, crate::Canvas::FORMAT),
            Overlay::new(&gpu, crate::Canvas::FORMAT),
        );
        let mut batch = Batch::new(&gpu, &frame);
        batch.draw(&mut a, &[]);
        assert!(!batch.submit());
        let solid = Quad::solid([0.0, 0.0, 4.0, 4.0], [255; 4]);
        let mut batch = Batch::new(&gpu, &frame);
        batch.draw(&mut a, &[solid]);
        batch.draw(&mut b, &[solid]);
        assert!(batch.submit());
    }

    #[test]
    #[should_panic(expected = "an overlay is drawn once per batch")]
    fn an_overlay_is_drawn_once_per_batch() {
        let gpu = Gpu::noop();
        let canvas = crate::Canvas::new(&gpu, [16, 16]);
        let frame = canvas.frame();
        let mut overlay = Overlay::new(&gpu, crate::Canvas::FORMAT);
        let solid = Quad::solid([0.0, 0.0, 4.0, 4.0], [255; 4]);
        let mut batch = Batch::new(&gpu, &frame);
        batch.draw(&mut overlay, &[solid]);
        batch.draw(&mut overlay, &[solid]);
    }

    #[test]
    #[should_panic(expected = "outside of an atlas of 4 by 4")]
    fn a_write_outside_of_the_atlas_is_refused() {
        let gpu = Gpu::noop();
        let mut overlay = Overlay::new(&gpu, crate::Canvas::FORMAT);
        overlay.resize_atlas(&gpu, [4, 4]);
        overlay.write_atlas(&gpu, [3, 0], [2, 1], &[0; 2]);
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
