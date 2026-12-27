//! Draws what egui makes. `egui-wgpu` does the same, but only for wgpu 30, and one program should
//! have one wgpu. This is the part of it that we need.

use egui::{TextureId, epaint};
use kepler_render::{Frame, Gpu};
use std::collections::HashMap;
use wgpu::{BufferUsages, ShaderStages, TextureFormat, TextureUsages};

pub struct Painter {
    pipeline: wgpu::RenderPipeline,
    size: wgpu::Buffer,
    size_group: wgpu::BindGroup,
    texture_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Our own pictures have no texture here: somebody else keeps it.
    textures: HashMap<TextureId, (Option<wgpu::Texture>, wgpu::BindGroup)>,
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
}

impl Painter {
    /// `format` is that of the frames.
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let device = gpu.device();
        let layout = |types: &[wgpu::BindingType]| {
            let entries: Vec<_> = (0..)
                .zip(types)
                .map(|(binding, ty)| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: ShaderStages::VERTEX_FRAGMENT,
                    ty: *ty,
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("ui"),
                entries: &entries,
            })
        };
        let size_layout = layout(&[wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        }]);
        let texture_layout = layout(&[
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        ]);
        let size = buffer(device, 16, BufferUsages::UNIFORM);
        let size_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui size"),
            layout: &size_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: size.as_entire_binding(),
            }],
        });
        Self {
            pipeline: pipeline(
                device,
                &[Some(&size_layout), Some(&texture_layout)],
                format.remove_srgb_suffix(),
            ),
            size,
            size_group,
            texture_layout,
            sampler: device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some("ui"),
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            textures: HashMap::new(),
            vertices: buffer(device, 1 << 16, BufferUsages::VERTEX),
            indices: buffer(device, 1 << 16, BufferUsages::INDEX),
        }
    }

    fn group(&self, gpu: &Gpu, view: &wgpu::TextureView) -> wgpu::BindGroup {
        gpu.device().create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ui texture"),
            layout: &self.texture_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
            ],
        })
    }

    /// Shows this picture wherever the UI asks for `id`.
    pub fn show(&mut self, gpu: &Gpu, id: TextureId, picture: &Frame) {
        let group = self.group(gpu, &picture.plain_view());
        self.textures.insert(id, (None, group));
    }

    /// Fills the whole frame. `scale` is pixels per point.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        scale: f32,
        mut textures: epaint::textures::TexturesDelta,
        parts: &[egui::ClippedPrimitive],
    ) {
        for (id, changes) in textures.set.drain() {
            for change in &changes {
                self.change_texture(gpu, id, change);
            }
        }
        let mut vertices: Vec<epaint::Vertex> = vec![];
        let mut indices: Vec<u32> = vec![];
        let mut draws = vec![];
        for part in parts {
            // The others are drawn by the program itself, and we have none.
            let epaint::Primitive::Mesh(mesh) = &part.primitive else {
                continue;
            };
            let (first, base) = (count(indices.len()), count(vertices.len()));
            indices.extend(mesh.indices.iter().map(|i| base + i));
            vertices.extend(&mesh.vertices);
            let [x, y, width, height] = clip(part.clip_rect, scale, frame.size());
            if width > 0 && height > 0 {
                draws.push((
                    [x, y, width, height],
                    mesh.texture_id,
                    first..count(indices.len()),
                ));
            }
        }
        let device = gpu.device();
        for (target, bytes, usage) in [
            (
                &mut self.vertices,
                bytemuck::cast_slice::<_, u8>(&vertices),
                BufferUsages::VERTEX,
            ),
            (
                &mut self.indices,
                bytemuck::cast_slice(&indices),
                BufferUsages::INDEX,
            ),
        ] {
            let size = bytes.len() as u64;
            if size > target.size() {
                *target = buffer(device, size.next_power_of_two(), usage);
            }
            gpu.queue().write_buffer(target, 0, bytes);
        }
        #[allow(clippy::cast_precision_loss)] // A window is never 2^24 pixels wide.
        let [width, height] = frame.size().map(|pixels| pixels as f32 / scale);
        let size = [width, height, 0.0, 0.0];
        gpu.queue()
            .write_buffer(&self.size, 0, bytemuck::bytes_of(&size));

        let view = frame.plain_view();
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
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
            pass.set_bind_group(0, &self.size_group, &[]);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
            for ([x, y, width, height], id, range) in draws {
                let (_, group) = &self.textures[&id];
                pass.set_scissor_rect(x, y, width, height);
                pass.set_bind_group(1, group, &[]);
                pass.draw_indexed(range, 0, 0..1);
            }
        }
        gpu.queue().submit([encoder.finish()]);
        // This frame may still use them, so not earlier.
        for id in textures.free.drain() {
            self.textures.remove(&id);
        }
    }

    fn change_texture(&mut self, gpu: &Gpu, id: TextureId, change: &epaint::ImageDelta) {
        let epaint::ImageData::Color(image) = &change.image;
        let [width, height] = change.image.resolution().map(count);
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        // Without a place it's a new texture, and with one it's a part of the old one.
        if change.pos.is_none() {
            let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
                label: Some("ui texture"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: TextureFormat::Rgba8Unorm,
                usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
                view_formats: &[],
                texture_binding_view_dimension: None,
            });
            let group = self.group(gpu, &texture.create_view(&Default::default()));
            self.textures.insert(id, (Some(texture), group));
        }
        let Some((Some(texture), _)) = self.textures.get(&id) else {
            unreachable!("egui changes only textures that it made");
        };
        let [x, y] = change.pos.unwrap_or_default().map(count);
        gpu.queue().write_texture(
            wgpu::TexelCopyTextureInfo {
                origin: wgpu::Origin3d { x, y, z: 0 },
                ..texture.as_image_copy()
            },
            bytemuck::cast_slice(image.pixels()),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(width * 4),
                rows_per_image: None,
            },
            size,
        );
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).expect("a UI that fits into memory")
}

/// Left, top, width and height in pixels, inside of the frame.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // A cast stops at zero.
fn clip(rect: egui::Rect, scale: f32, [width, height]: [u32; 2]) -> [u32; 4] {
    let pixel = |points: f32, most: u32| ((points * scale).round() as u32).min(most);
    let (left, top) = (pixel(rect.min.x, width), pixel(rect.min.y, height));
    let (right, bottom) = (pixel(rect.max.x, width), pixel(rect.max.y, height));
    let across = right.saturating_sub(left);
    [left, top, across, bottom.saturating_sub(top)]
}

fn buffer(device: &wgpu::Device, size: u64, usage: BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("ui"),
        size,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn pipeline(
    device: &wgpu::Device,
    groups: &[Option<&wgpu::BindGroupLayout>],
    format: TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("painter.wgsl"));
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ui"),
        bind_group_layouts: groups,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("ui"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vertex"),
            compilation_options: Default::default(),
            buffers: &[Some(wgpu::VertexBufferLayout {
                array_stride: size_of::<epaint::Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Unorm8x4],
            })],
        },
        // egui doesn't care which side of a triangle is in front.
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fragment"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use egui::{Color32, Pos2, Rect};
    use kepler_render::Canvas;
    use std::io::Write;
    use wgpu::naga;

    /// `None` on a machine without a graphics card.
    pub fn gpu() -> Option<Gpu> {
        match pollster::block_on(Gpu::new()) {
            Ok(gpu) => Some(gpu),
            Err(e) => {
                // `eprintln!` would be hidden, because the test passes.
                let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
                None
            }
        }
    }

    const TEXELS: TextureId = TextureId::Managed(0);
    const PICTURE: TextureId = TextureId::User(0);
    /// Places in the texture: a white texel, a half covered one, and between black and white.
    const WHITE: Pos2 = Pos2::new(0.125, 0.5);
    const HALF: Pos2 = Pos2::new(0.375, 0.5);
    const EDGE: Pos2 = Pos2::new(0.75, 0.5);

    /// Fills a small picture with these layers, from the back.
    fn paint(gpu: &Gpu, below: Option<&Canvas>, layers: &[(TextureId, Pos2, Color32)]) -> Canvas {
        let canvas = Canvas::new(gpu, [4, 4]);
        let mut painter = Painter::new(gpu, Canvas::FORMAT);
        if let Some(below) = below {
            painter.show(gpu, PICTURE, &below.frame());
        }
        let half = Color32::from_white_alpha(128);
        let texels = vec![Color32::WHITE, half, Color32::BLACK, Color32::WHITE];
        let image = egui::ColorImage::new([4, 1], texels);
        let mut textures = epaint::textures::TexturesDelta::default();
        let change = epaint::ImageDelta::full(image, egui::TextureOptions::LINEAR);
        textures.set.entry(TEXELS).or_default().push(change);
        let all = Rect::from_min_size(Pos2::ZERO, egui::vec2(4.0, 4.0));
        let parts: Vec<_> = layers
            .iter()
            .map(|(id, uv, color)| {
                let mut mesh = egui::Mesh::with_texture(*id);
                mesh.add_rect_with_uv(all, Rect::from_min_max(*uv, *uv), *color);
                egui::ClippedPrimitive {
                    clip_rect: all,
                    primitive: epaint::Primitive::Mesh(mesh),
                }
            })
            .collect();
        painter.draw(gpu, &canvas.frame(), 1.0, textures, &parts);
        canvas
    }

    /// egui expects colors to mix in sRGB, where half of white over black is 128.
    #[test]
    fn colors_mix_in_srgb() {
        let Some(gpu) = gpu() else { return };
        let half = Color32::from_white_alpha(128);
        let (white, black) = (Color32::WHITE, Color32::BLACK);
        for (below, uv, color, want) in [
            (white, WHITE, half, 255),
            (black, WHITE, half, 128),
            // The edge of a letter.
            (white, HALF, white, 255),
            (black, HALF, white, 128),
            // Half black over white.
            (white, WHITE, Color32::from_black_alpha(128), 127),
            (black, EDGE, white, 128),
        ] {
            let layers = [(TEXELS, WHITE, below), (TEXELS, uv, color)];
            let pixels = paint(&gpu, None, &layers).read(&gpu).unwrap();
            let [red, green, blue, alpha] = [0, 1, 2, 3].map(|i| pixels[i]);
            let case = format!("{color:?} at {uv:?} over {below:?}: {red}, not {want}");
            // Graphics cards may round a half either way.
            assert!(red.abs_diff(want) <= 1, "{case}");
            assert_eq!([green, blue, alpha], [red, red, 255], "{case}");
        }
    }

    #[test]
    fn a_picture_keeps_its_colors() {
        let Some(gpu) = gpu() else { return };
        let color = Color32::from_rgb(200, 90, 10);
        let picture = paint(&gpu, None, &[(TEXELS, WHITE, color)]);
        let shown = paint(&gpu, Some(&picture), &[(PICTURE, WHITE, Color32::WHITE)]);
        assert_eq!(shown.read(&gpu).unwrap()[..4], color.to_array());
    }

    /// Also on a machine without a graphics card, where nothing else reads the shader.
    #[test]
    fn the_shader_is_valid() {
        let source = include_str!("painter.wgsl");
        let module = naga::front::wgsl::parse_str(source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    }

    /// wgpu panics if a part of the clip is outside.
    #[test]
    fn a_clip_stays_inside_of_the_frame() {
        let rect = |a, b, c, d| Rect::from_min_max(Pos2::new(a, b), Pos2::new(c, d));
        let size = [100, 80];
        assert_eq!(clip(rect(1.0, 2.0, 11.0, 7.0), 2.0, size), [2, 4, 20, 10]);
        assert_eq!(clip(rect(-9.0, -9.0, 1e9, 1e9), 2.0, size), [0, 0, 100, 80]);
        assert_eq!(clip(Rect::EVERYTHING, 1.0, size), [0, 0, 100, 80]);
        for empty in [rect(200.0, 0.0, 300.0, 9.0), Rect::NOTHING] {
            let [x, y, width, height] = clip(empty, 1.0, size);
            assert!(x <= 100 && y <= 80 && width * height == 0);
        }
    }
}
