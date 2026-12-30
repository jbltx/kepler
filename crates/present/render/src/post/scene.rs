//! What the renderer needs for post effects: the scene's layers with several samples, the chain
//! that runs on what they resolve to, and the pass that puts its result on the frame.

use super::{COLOR, Camera, Chain, DEPTH, NORMALS, Passes, SURFACE};
use crate::stats::{Meter, bytes};
use crate::{Error, Frame, Gpu};
use wgpu::{TextureFormat, TextureUsages};

/// What the scene draws into: light, normals, the surface and depth, with the same samples.
pub(crate) struct Layers {
    size: [u32; 2],
    samples: u32,
    /// Light, normals and the surface, which resolve to the chain's. With 1 sample there are
    /// none: the scene draws into the chain's own.
    pub colors: Option<[wgpu::TextureView; 3]>,
    pub depth: wgpu::TextureView,
    depth_group: wgpu::BindGroup,
}

pub(crate) struct Scene {
    pub chain: Chain,
    /// From a depth with 1 sample, then from one with several.
    copy_depth: [wgpu::RenderPipeline; 2],
    present: wgpu::RenderPipeline,
    layers: Option<Layers>,
}

fn full_screen(
    device: &wgpu::Device,
    source: &str,
    entry: &str,
    format: TextureFormat,
) -> wgpu::RenderPipeline {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(entry),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(entry),
        layout: None,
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
            entry_point: Some(entry),
            compilation_options: Default::default(),
            targets: &[Some(format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

impl Scene {
    /// # Errors
    /// If the passes are wrong, see [`Chain::new`].
    pub fn new(gpu: &Gpu, passes: &Passes, format: TextureFormat) -> Result<Self, Error> {
        let device = &gpu.device;
        Ok(Self {
            chain: Chain::new(gpu, passes)?,
            copy_depth: [false, true].map(|multisampled| {
                full_screen(
                    device,
                    &crate::depth_source(include_str!("copy_depth.wgsl"), multisampled),
                    "copy_depth",
                    TextureFormat::R32Float,
                )
            }),
            present: full_screen(device, include_str!("present.wgsl"), "present", format),
            layers: None,
        })
    }

    /// The layers for frames of `size` with `samples`, made again when either changes.
    pub fn layers(
        &mut self,
        gpu: &Gpu,
        size: [u32; 2],
        samples: u32,
        depth: TextureFormat,
    ) -> &Layers {
        self.chain.prepare(gpu, size, 1);
        if (self.layers.as_ref()).is_none_or(|l| l.size != size || l.samples != samples) {
            let layer = |format, usage| {
                let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("scene layer"),
                    size: wgpu::Extent3d {
                        width: size[0],
                        height: size[1],
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: samples,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: TextureUsages::RENDER_ATTACHMENT | usage,
                    view_formats: &[],
                    texture_binding_view_dimension: None,
                });
                texture.create_view(&Default::default())
            };
            let hdr = TextureFormat::Rgba16Float;
            let depth = layer(depth, TextureUsages::TEXTURE_BINDING);
            let depth_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene depth"),
                layout: &self.copy_depth[usize::from(samples > 1)].get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&depth),
                }],
            });
            let colors =
                (samples > 1).then(|| [(); 3].map(|()| layer(hdr, TextureUsages::empty())));
            self.layers = Some(Layers {
                size,
                samples,
                colors,
                depth,
                depth_group,
            });
        }
        self.layers.as_ref().expect("made above")
    }

    /// Bytes of the layers and of the chain's targets.
    pub fn bytes(&self) -> u64 {
        let layers = self.layers.as_ref().map_or(0, |l| {
            (l.colors.iter().flatten())
                .chain([&l.depth])
                .map(|v| bytes(v.texture()))
                .sum()
        });
        layers + self.chain.bytes()
    }

    /// Where the layers resolve to: the chain's light, normals and surface.
    pub fn resolved(&self) -> [wgpu::TextureView; 3] {
        [COLOR, NORMALS, SURFACE]
            .map(|name| self.chain.input(0, name).create_view(&Default::default()))
    }

    /// After the scene: its depth to the chain, the chain's passes, and the result to `frame`.
    pub fn finish(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        camera: &Camera,
        frame: &Frame,
        meter: &mut Meter,
    ) {
        let layers = self.layers.as_ref().expect("layers before finish");
        let depth = self.chain.input(0, DEPTH).create_view(&Default::default());
        {
            let timed = meter.pass("scene");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("scene depth"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &depth,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::WHITE),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                timestamp_writes: meter.render(timed),
                ..Default::default()
            });
            pass.set_pipeline(&self.copy_depth[usize::from(layers.samples > 1)]);
            pass.set_bind_group(0, &layers.depth_group, &[]);
            pass.draw(0..3, 0..1);
        }
        self.chain
            .run_measured(gpu, encoder, std::slice::from_ref(camera), meter, None);
        let result = self.chain.output(0, COLOR).create_view(&Default::default());
        let timed = meter.pass("present");
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("present"),
            layout: &self.present.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&result),
            }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("present"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &frame.view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            timestamp_writes: meter.render(timed),
            ..Default::default()
        });
        pass.set_pipeline(&self.present);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}
