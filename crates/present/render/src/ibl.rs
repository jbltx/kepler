//! Light from all around: image-based lighting, from parts that a block can combine as it
//! combines post passes.
//!
//! - **Cube targets.** A [`Cube`] holds light beyond 1, any size, with smaller levels.
//!   [`Renderer::capture`](crate::Renderer::capture) draws the scene into one from a point.
//! - **Prefilter.** [`Filter`] makes a cube's smaller levels, prefilters one by GGX for each
//!   roughness, and makes what a matt surface gives back of it. The split-sum table that weighs
//!   the result is [`brdf::SPLIT_SUM`](crate::brdf::SPLIT_SUM), made once.
//! - **Environment.** [`Filter::sky`] draws a sky made in code, the light of every frame unless
//!   [`Renderer::set_environment`](crate::Renderer::set_environment) gives another.
//! - **Reflection probes.** A [`Probe`] is a cube captured at a point, which reflects a box such as
//!   the walls of a room. See [`Renderer::set_probes`](crate::Renderer::set_probes).
//!
//! Probes are pictures, never state: the simulation knows nothing of them.
//!
//! `ibl.wgsl` and `cube.wgsl` draw. This file has the same in Rust, where tests measure it: that
//! energy is kept, that the prefiltered levels are the integral, and that a box reflects a point
//! where it should.

use crate::brdf::{self, Surface};
use crate::{Gpu, view};
use kepler_math::Vec3;
use wgpu::{TextureFormat, TextureUsages};

/// The most [`Probe`]s that a frame has.
pub const PROBES: usize = 4;
/// The width of each face of a probe's cube, in pixels.
pub const PROBE_SIZE: u32 = 128;
/// Levels of a probe's cube, from the mirror to roughness 1. The last is 4 pixels wide, enough
/// for the widest lobe.
pub const LEVELS: u32 = 6;
/// The width of each face of what a matt surface gives back. It changes slowly.
pub const IRRADIANCE_SIZE: u32 = 16;
/// Light beyond 1, which can be filtered.
pub const FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// A reflection probe: the scene captured in a cube at a point, which lights what is inside its
/// box. A surface reflects what the probe saw as if it all lay on the box, so a room's walls are
/// where they should be in a mirror (box projection). Overlapping probes blend, and the sky lights
/// the rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Probe {
    /// Where its cube is captured, inside its box.
    pub at: Vec3,
    /// The corners of its box, such as the walls, floor and ceiling of a room.
    pub low: Vec3,
    pub high: Vec3,
    /// In metres: a point inside the box takes all its light from the probe, and less up to this
    /// far outside it, so that probes blend.
    pub fade: f32,
}

impl Probe {
    /// A probe at the middle of the box from `low` to `high`.
    #[must_use]
    pub fn room(low: Vec3, high: Vec3, fade: f32) -> Self {
        Self {
            at: (low + high) * 0.5,
            low,
            high,
            fade,
        }
    }
}

/// A [`Probe`] for the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ProbeBox {
    pub(crate) low: [f32; 3],
    pub(crate) fade: f32,
    pub(crate) high: [f32; 3],
    padding: f32,
    pub(crate) at: [f32; 3],
    more_padding: f32,
}

impl ProbeBox {
    pub(crate) fn new(p: &Probe) -> Self {
        let v = |v: Vec3| [v.x, v.y, v.z];
        Self {
            low: v(p.low),
            fade: p.fade,
            high: v(p.high),
            padding: 0.0,
            at: v(p.at),
            more_padding: 0.0,
        }
    }
}

/// Cube textures of light beyond 1, with smaller levels, one or several in an array.
pub struct Cube {
    texture: wgpu::Texture,
}

impl Cube {
    /// Bytes of every level of every face.
    pub(crate) fn bytes(&self) -> u64 {
        crate::stats::bytes(&self.texture)
    }

    /// `count` cubes, each face `size` pixels wide, with `levels` levels, at most as many as halve
    /// the size down to 1.
    ///
    /// # Panics
    /// If `size` or `count` is 0.
    #[must_use]
    pub fn new(gpu: &Gpu, size: u32, levels: u32, count: u32) -> Self {
        assert!(size > 0 && count > 0, "a cube of nothing");
        let most = u32::BITS - size.leading_zeros();
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cube"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 6 * count,
            },
            mip_level_count: levels.clamp(1, most),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: TextureUsages::RENDER_ATTACHMENT
                | TextureUsages::TEXTURE_BINDING
                | TextureUsages::COPY_SRC
                | TextureUsages::COPY_DST,
            view_formats: &[],
            texture_binding_view_dimension: Some(if count > 1 {
                wgpu::TextureViewDimension::CubeArray
            } else {
                wgpu::TextureViewDimension::Cube
            }),
        });
        Self { texture }
    }

    /// The width of a face, in pixels.
    #[must_use]
    pub fn size(&self) -> u32 {
        self.texture.width()
    }

    #[must_use]
    pub fn levels(&self) -> u32 {
        self.texture.mip_level_count()
    }

    /// How many cubes.
    #[must_use]
    pub fn count(&self) -> u32 {
        self.texture.depth_or_array_layers() / 6
    }

    #[cfg(test)]
    pub(crate) fn texture(&self) -> &wgpu::Texture {
        &self.texture
    }

    /// All of it, as the shaders read it: a cube, or an array of cubes.
    pub(crate) fn view(&self) -> wgpu::TextureView {
        let dimension = if self.count() > 1 {
            wgpu::TextureViewDimension::CubeArray
        } else {
            wgpu::TextureViewDimension::Cube
        };
        self.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(dimension),
            ..Default::default()
        })
    }

    /// Paints each face of the first level of cube `index` with `light`, the light that comes
    /// from a direction, such as an environment made in code.
    pub fn paint(&self, gpu: &Gpu, index: u32, light: impl Fn(Vec3) -> [f32; 3]) {
        let size = self.size();
        for face in 0..6 {
            let mut bytes = Vec::with_capacity(size as usize * size as usize * 8);
            for y in 0..size {
                for x in 0..size {
                    #[allow(clippy::cast_precision_loss)] // A face is never 2^24 pixels wide.
                    let uv = [
                        (x as f32 + 0.5) / size as f32,
                        (y as f32 + 0.5) / size as f32,
                    ];
                    let [r, g, b] = light(direction(face, uv));
                    for c in [r, g, b, 1.0] {
                        bytes.extend_from_slice(&half(c).to_le_bytes());
                    }
                }
            }
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &self.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: index * 6 + u32::try_from(face).expect("six"),
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &bytes,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(size * 8),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
        }
    }

    /// The first cube, with all its levels or only `level`.
    fn first(&self, level: Option<u32>) -> wgpu::TextureView {
        self.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            base_mip_level: level.unwrap_or(0),
            mip_level_count: level.map(|_| 1),
            array_layer_count: Some(6),
            ..Default::default()
        })
    }

    /// One face of one level of cube `cube`, to draw into.
    pub(crate) fn face(&self, cube: u32, face: u32, level: u32) -> wgpu::TextureView {
        self.texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2),
            base_mip_level: level,
            mip_level_count: Some(1),
            base_array_layer: cube * 6 + face,
            array_layer_count: Some(1),
            ..Default::default()
        })
    }
}

/// Which face and level a pass of `cube.wgsl` draws, and how many levels its target has, in the
/// index of its instance: a pass needs no buffer.
fn job(face: u32, level: u32, levels: u32) -> u32 {
    face | level << 3 | levels << 8
}

/// The passes that fill cubes: the sky, smaller levels, and the prefiltered light around. Each
/// adds its passes to an encoder.
pub struct Filter {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// For the sky, which reads nothing: its layout still wants a cube, and the one it draws
    /// into can't be it.
    blank: wgpu::BindGroup,
    sky: wgpu::RenderPipeline,
    downsample: wgpu::RenderPipeline,
    specular: wgpu::RenderPipeline,
    irradiance: wgpu::RenderPipeline,
}

impl Filter {
    #[must_use]
    pub fn new(gpu: &Gpu) -> Self {
        let device = &gpu.device;
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cube source"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::Cube,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cube"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cube.wgsl"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let pipeline = |entry: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &module,
                    entry_point: Some("full_face"),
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
                    targets: &[Some(FORMAT.into())],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cube"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let blank = group(gpu, &layout, &sampler, &Cube::new(gpu, 1, 1, 1).first(None));
        Self {
            sky: pipeline("sky_face"),
            downsample: pipeline("downsample"),
            specular: pipeline("specular"),
            irradiance: pipeline("irradiance"),
            blank,
            layout,
            sampler,
        }
    }

    fn group(&self, gpu: &Gpu, source: &wgpu::TextureView) -> wgpu::BindGroup {
        group(gpu, &self.layout, &self.sampler, source)
    }

    /// One pass for each face of `level` of cube `cube` of `target`.
    fn faces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        group: &wgpu::BindGroup,
        target: &Cube,
        cube: u32,
        level: u32,
    ) {
        for face in 0..6 {
            let view = target.face(cube, face, level);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cube face"),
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
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, group, &[]);
            let job = job(face, level, target.levels());
            pass.draw(0..3, job..job + 1);
        }
    }

    /// The sky made in code into the first level of cube `cube` of `target`: deeper blue towards
    /// the zenith, the colour behind the scene at the horizon, and the ground below. It has no
    /// sun, which lights the scene itself.
    pub fn sky(&self, encoder: &mut wgpu::CommandEncoder, target: &Cube, cube: u32) {
        self.faces(encoder, &self.sky, &self.blank, target, cube, 0);
    }

    /// Each smaller level of the first cube of `cube` from the one above it.
    pub fn downsample(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, cube: &Cube) {
        for level in 1..cube.levels() {
            let group = self.group(gpu, &cube.first(Some(level - 1)));
            self.faces(encoder, &self.downsample, &group, cube, 0, level);
        }
    }

    /// Each level of cube `cube` of `target` from the first cube of `source`, which has its
    /// smaller levels: by GGX of roughness `level / (levels - 1)`, the first a mirror.
    pub fn specular(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        source: &Cube,
        target: &Cube,
        cube: u32,
    ) {
        let group = self.group(gpu, &source.first(None));
        for level in 0..target.levels() {
            self.faces(encoder, &self.specular, &group, target, cube, level);
        }
    }

    /// What a white matt surface gives back of the first cube of `source`, into the first level
    /// of cube `cube` of `target`.
    pub fn irradiance(
        &self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        source: &Cube,
        target: &Cube,
        cube: u32,
    ) {
        let group = self.group(gpu, &source.first(None));
        self.faces(encoder, &self.irradiance, &group, target, cube, 0);
    }
}

fn group(
    gpu: &Gpu,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    source: &wgpu::TextureView,
) -> wgpu::BindGroup {
    gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("cube source"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(source),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// The shader of [`Filter`], with the BRDF that it calls. It reads none of the BRDF's tables, so
/// they need no binding.
fn shader() -> String {
    brdf::wgsl(1, 0) + include_str!("brdf.wgsl") + include_str!("cube.wgsl")
}

/// The direction of a point of face `face` of a cube, `uv` across it from its top left corner,
/// of length one. As `face_direction` in `cube.wgsl`.
#[must_use]
pub fn direction(face: usize, [u, v]: [f32; 2]) -> Vec3 {
    let [right, up, ahead] = view::FACES[face];
    let (s, t) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
    (ahead + right * s - up * t).normalized().unwrap_or(ahead)
}

/// The face of a cube that `d` points through, and where on it, from its top left corner. The
/// inverse of [`direction`].
#[must_use]
pub fn place(d: Vec3) -> (usize, [f32; 2]) {
    let along = [d.x, -d.x, d.y, -d.y, d.z, -d.z];
    let face = (0..6)
        .max_by(|&a, &b| along[a].total_cmp(&along[b]))
        .unwrap_or(0);
    let [right, up, _] = view::FACES[face];
    let depth = along[face];
    let (s, t) = (right.dot(d) / depth, -up.dot(d) / depth);
    (face, [(s + 1.0) / 2.0, (t + 1.0) / 2.0])
}

/// The bits of a half float, rounded to the nearest: what [`FORMAT`] holds. Below its least
/// normal number it is 0, above its most the most, and something that isn't a number 0.
fn half(x: f32) -> u16 {
    let x = if x.is_nan() { 0.0 } else { x };
    let bits = x.to_bits();
    let sign = u16::try_from((bits >> 16) & 0x8000).expect("one bit");
    let exponent = i64::from((bits >> 23) & 0xff) - 127 + 15;
    if exponent <= 0 {
        return sign;
    }
    let mantissa = bits & 0x7f_ffff;
    let exponent = u32::try_from(exponent.min(31)).expect("small");
    let rounded = (exponent << 10) + ((mantissa + 0x1000) >> 13);
    sign | u16::try_from(rounded.min(0x7bff)).expect("fits")
}

/// What a surface gives back of the light around it, as `around_light` in `ibl.wgsl`:
/// `specular` is the light around the mirrored direction, prefiltered for its roughness, and
/// `irradiance` what a white matt surface gives back. What the split sum leaves out of a rough
/// surface's shine comes back as diffuse light (Fdez-Agüera 2019), so a white surface in a white
/// world gives back all of it.
#[must_use]
pub fn around_light(s: &Surface, nv: f32, specular: [f32; 3], irradiance: [f32; 3]) -> [f32; 3] {
    let [scale, bias] = brdf::split_sum(s.roughness, nv);
    std::array::from_fn(|i| {
        let (single_d, multiple_d) = scattered(brdf::DIELECTRIC, scale, bias);
        let (single_m, multiple_m) = scattered(s.color[i], scale, bias);
        let m = s.metalness;
        let left = (1.0 - single_d - multiple_d) * s.color[i];
        let single = single_d + (single_m - single_d) * m;
        let multiple = multiple_d + (multiple_m - multiple_d) * m;
        single * specular[i] + (multiple + left * (1.0 - m)) * irradiance[i]
    })
}

/// What one bounce of the shine gives back of the light around, and what more bounces do.
fn scattered(f0: f32, scale: f32, bias: f32) -> (f32, f32) {
    let single = f0 * scale + bias;
    let kept = scale + bias;
    let average = f0 + (1.0 - f0) / 21.0;
    let multiple = single * average / (1.0 - (1.0 - kept) * average) * (1.0 - kept);
    (single, multiple)
}

/// Where to look in `probe`'s cube for the light that comes to `p` from `direction`: towards
/// where the ray leaves its box, as `box_projected` in `ibl.wgsl`. A point outside the box, in
/// the probe's fade, looks from the nearest point of the box.
#[must_use]
pub fn box_projected(p: Vec3, direction: Vec3, probe: &Probe) -> Vec3 {
    const NEVER: f32 = 3.0e38;
    let q = Vec3::new(
        p.x.clamp(probe.low.x, probe.high.x),
        p.y.clamp(probe.low.y, probe.high.y),
        p.z.clamp(probe.low.z, probe.high.z),
    );
    // Along an axis that the ray doesn't go, it never leaves. Only exact zero: a ray that leaves
    // a face at a grazing angle still leaves through it.
    let leaves = |q: f32, d: f32, low: f32, high: f32| {
        if d == 0.0 {
            NEVER
        } else {
            ((high - q) / d).max((low - q) / d)
        }
    };
    let t = leaves(q.x, direction.x, probe.low.x, probe.high.x)
        .min(leaves(q.y, direction.y, probe.low.y, probe.high.y))
        .min(leaves(q.z, direction.z, probe.low.z, probe.high.z));
    // A tiny direction can overflow to infinity: it goes nowhere.
    let t = if t >= NEVER { 0.0 } else { t };
    q + direction * t - probe.at
}

/// How much `probe` lights `p`, as `probe_weight` in `ibl.wgsl`: 1 inside its box, less to 0 at
/// `fade` outside.
#[must_use]
pub fn weight(p: Vec3, probe: &Probe) -> f32 {
    let outside = |p: f32, low: f32, high: f32| (low - p).max(p - high).max(0.0);
    let away = Vec3::new(
        outside(p.x, probe.low.x, probe.high.x),
        outside(p.y, probe.low.y, probe.high.y),
        outside(p.z, probe.low.z, probe.high.z),
    );
    (1.0 - away.length() / probe.fade.max(1e-4)).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests;
