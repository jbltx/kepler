use crate::ibl::{Cube, Filter, IRRADIANCE_SIZE, LEVELS, PROBE_SIZE, PROBES, ProbeBox};
use crate::mesh::{Mesh, Vertex, capsule, cube};
use crate::post::{Camera, Passes, scene::Scene};
use crate::texture::{Pictures, Textures};
use crate::view::{Matrix, face_matrix};
use crate::{Beam, Error, Figure, Frame, Gpu, Light, Material, Probe, Shape, Thing, View};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::ops::Range;
use wgpu::util::DeviceExt;
use wgpu::{BufferUsages, ShaderStages, TextureFormat, TextureUsages};

const DEPTH: TextureFormat = TextureFormat::Depth32Float;
/// Light that isn't limited to 1, for post effects.
const HDR: TextureFormat = TextureFormat::Rgba16Float;
/// Smooth edges. Every graphics card can do 4.
const SAMPLES: u32 = 4;
const SHADOW_MAP: u16 = 2048;
/// Linear light.
const SKY: [f32; 3] = [0.50, 0.63, 0.78];
/// The light of the sun on a surface that faces it, over π: what a white matt surface gives back.
const SUN: [f32; 3] = [1.15, 1.08, 0.96];
/// The most [`Light`]s that a frame has. See [`Renderer::set_lights`].
pub const LIGHTS: usize = 8;

/// The shader, the BRDF that it calls and the BRDF's table, and the light around.
fn shader() -> String {
    format!(
        "const PROBES: u32 = {PROBES}u;\nconst LEVELS: u32 = {LEVELS}u;\n{}{}{}{}",
        crate::brdf::wgsl(),
        include_str!("brdf.wgsl"),
        include_str!("ibl.wgsl"),
        include_str!("shader.wgsl")
    )
}

/// The globals of a frame, then those of each face of each probe it captures: a pass picks its
/// own with an offset.
const GLOBALS: usize = 1 + 6 * PROBES;
/// Apart by as much as every graphics card allows for an offset.
const GLOBALS_STRIDE: u64 = (size_of::<Globals>() as u64).next_multiple_of(256);

/// How to paint a [`Thing`], for the last part of its color. The shader compares with 0.75 and 0.25.
const SQUARES: u8 = 255;
const SIGN: u8 = 128;
const PLAIN: u8 = 0;

/// As in the shader, where a `vec3f` starts at a multiple of 16 bytes.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Globals {
    picture_from_world: Matrix,
    sun_from_world: Matrix,
    eye: [f32; 3],
    sight: f32,
    to_sun: [f32; 3],
    shadow_pixel: f32,
    sky: [f32; 3],
    /// How many of `lights` there are.
    lamps: u32,
    sun: [f32; 3],
    /// How many of `probes` there are.
    probe_count: u32,
    lights: [Lamp; LIGHTS],
    probes: [ProbeBox; PROBES],
}

/// A [`Light`] for the shader.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
struct Lamp {
    at: [f32; 3],
    reach: f32,
    /// Linear, times the strength and π, as [`SUN`] is.
    color: [f32; 3],
    /// The cone: `dot(toward, -to_light) * scale + offset`, between 0 and 1, then squared, as
    /// glTF's KHR_lights_punctual has it. With 0 and 1 it lights all around.
    scale: f32,
    toward: [f32; 3],
    offset: f32,
}

impl Lamp {
    fn new(light: &Light) -> Self {
        let (toward, scale, offset) = match light.beam {
            Beam::Around => (Vec3::Y, 0.0, 1.0),
            Beam::Cone {
                toward,
                inner,
                outer,
            } => {
                let outer = outer.clamp(0.0, std::f32::consts::PI);
                let (inner, outer) = (inner.clamp(0.0, outer).cos(), outer.cos());
                // Narrow cones keep their real width: their cosines differ by less than 1e-4.
                // Only a cone of no width, at the resolution of f32 near 1, gets a hard edge.
                let scale = 1.0 / (inner - outer).max(f32::EPSILON);
                (
                    toward.normalized().unwrap_or(-Vec3::Y),
                    scale,
                    -outer * scale,
                )
            }
        };
        let strength = light.strength.max(0.0) * std::f32::consts::PI;
        Self {
            at: [light.at.x, light.at.y, light.at.z],
            reach: light.reach.max(0.0),
            color: light.color.map(|c| linear(c) * strength),
            scale,
            toward: [toward.x, toward.y, toward.z],
            offset,
        }
    }
}

/// From sRGB, as the shader turns colours into light.
fn linear(c: u8) -> f32 {
    (f32::from(c) / 255.0).powf(2.2)
}

/// The lamps of a frame: at most [`LIGHTS`], those nearest to `eye`, which light what one sees
/// best. Those that give no light are left out. A tie keeps the order given.
fn lamps(lights: &[Light], eye: Vec3) -> Vec<Lamp> {
    let mut lit: Vec<&Light> = lights
        .iter()
        .filter(|l| l.strength > 0.0 && l.reach > 0.0 && l.color != [0; 3] && l.at.is_finite())
        .collect();
    lit.sort_by(|a, b| {
        let far = |l: &Light| (l.at - eye).length_squared();
        far(a).total_cmp(&far(b))
    });
    lit.into_iter().take(LIGHTS).map(Lamp::new).collect()
}

/// A [`Thing`] for the shader.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Instance {
    center: [f32; 3],
    half: f32,
    rotation: [f32; 4],
    size: [f32; 3],
    color: [u8; 4],
    glow: f32,
    /// Roughness and metalness.
    material: [f32; 2],
}

impl Instance {
    fn new(thing: &Thing, is_sign: bool) -> Self {
        let (size, half) = match thing.shape {
            Shape::Box { half } => ([half.x, half.y, half.z], 0.0),
            Shape::Sphere { radius } => ([radius; 3], 0.0),
            Shape::Capsule { half, radius } => ([radius; 3], half),
        };
        let (p, q) = (thing.at.position, thing.at.rotation);
        let [r, g, b] = thing.color;
        let paint = match (is_sign, thing.squares) {
            (true, _) => SIGN,
            (false, true) => SQUARES,
            (false, false) => PLAIN,
        };
        Self {
            center: [p.x, p.y, p.z],
            half,
            rotation: [q.x, q.y, q.z, q.w],
            size,
            color: [r, g, b, paint],
            glow: thing.glow,
            material: material(thing.material),
        }
    }

    fn figure(figure: &Figure) -> Self {
        let (p, q) = (figure.at.position, figure.at.rotation);
        let [r, g, b] = figure.color;
        Self {
            center: [p.x, p.y, p.z],
            half: 0.0,
            rotation: [q.x, q.y, q.z, q.w],
            size: [figure.scale; 3],
            color: [r, g, b, PLAIN],
            glow: 0.0,
            material: material(figure.material),
        }
    }
}

fn material(m: Material) -> [f32; 2] {
    let m = m.clamped();
    [m.roughness, m.metalness]
}

/// The meshes of all [`Figure`]s of a frame, one after the other. The indices of each count from
/// its first vertex.
#[derive(Default)]
struct Figures {
    vertices: Vec<Vertex>,
    indices: Vec<u32>,
    /// Indices, the first vertex, and the instance of each figure.
    draws: Vec<(Range<u32>, i32, u32)>,
    /// The group of the pictures of each figure.
    pictures: Vec<Pictures>,
}

impl Figures {
    /// Adds an instance for each figure, and sends their pictures that are new.
    fn new(
        figures: &[Figure],
        instances: &mut Vec<Instance>,
        mut pictures: impl FnMut(&Figure) -> Pictures,
    ) -> Self {
        let mut all = Self::default();
        for figure in figures {
            debug_assert_eq!(figure.positions.len(), figure.normals.len());
            debug_assert!(figure.uvs.is_empty() || figure.uvs.len() == figure.positions.len());
            let uv = |i: usize| figure.uvs.get(i).copied().unwrap_or_default();
            let count = |n: usize| u32::try_from(n).expect("fewer vertices than memory holds");
            let base = i32::try_from(all.vertices.len()).expect("fewer vertices than memory holds");
            let start = count(all.indices.len());
            all.vertices.extend(
                figure
                    .positions
                    .iter()
                    .zip(&figure.normals)
                    .enumerate()
                    .map(|(i, (p, n))| Vertex {
                        position: [p.x, p.y, p.z],
                        normal: [n.x, n.y, n.z],
                        end: 0.0,
                        uv: uv(i),
                    }),
            );
            all.indices.extend(figure.indices.iter());
            let instance = count(instances.len());
            instances.push(Instance::figure(figure));
            all.draws
                .push((start..count(all.indices.len()), base, instance));
            all.pictures.push(pictures(figure));
        }
        all
    }
}

/// A mesh on the graphics card.
struct Model {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
}

impl Model {
    fn new(gpu: &Gpu, mesh: &Mesh) -> Self {
        let buffer = |contents, usage| {
            let label = Some("mesh");
            gpu.device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label,
                    contents,
                    usage,
                })
        };
        Self {
            vertices: buffer(bytemuck::cast_slice(&mesh.vertices), BufferUsages::VERTEX),
            indices: buffer(bytemuck::cast_slice(&mesh.indices), BufferUsages::INDEX),
            count: u32::try_from(mesh.indices.len()).expect("a small mesh"),
        }
    }
}

pub struct Renderer {
    format: TextureFormat,
    picture: wgpu::RenderPipeline,
    /// The same into the layers of post effects: light beyond 1, normals, roughness and
    /// metalness.
    picture_layers: wgpu::RenderPipeline,
    /// The same into a face of a cube: light beyond 1, one sample, mirrored.
    capture: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    /// [`GLOBALS`] of them, [`GLOBALS_STRIDE`] apart.
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    shadow_map: wgpu::TextureView,
    shadow_group: wgpu::BindGroup,
    cube: Model,
    capsule: Model,
    instances: wgpu::Buffer,
    /// For [`Figure`]s: vertices and indices, which grow as needed.
    figure_vertices: wgpu::Buffer,
    figure_indices: wgpu::Buffer,
    /// The pictures of figures, and plain ones for things.
    textures: Textures,
    /// Color and depth with [`SAMPLES`], for frames of this size.
    layers: Option<([u32; 2], wgpu::TextureView, wgpu::TextureView)>,
    /// Post effects, when there are.
    post: Option<Scene>,
    lights: Vec<Light>,
    filter: Filter,
    /// The light around, prefiltered by roughness: the environment's cube, then each probe's.
    environment: Cube,
    /// What a white matt surface gives back of each of them.
    irradiance: Cube,
    environment_group: wgpu::BindGroup,
    /// Where a probe is captured, before it is filtered into `environment`.
    scratch: Cube,
    /// Depth for capturing cubes of this size.
    capture_depth: Option<(u32, wgpu::TextureView)>,
    probes: Vec<Probe>,
    /// Whether each probe waits to be captured.
    stale: Vec<bool>,
}

/// What a frame draws, on the graphics card.
struct Drawn {
    things: [Part; 2],
    signs: [Part; 2],
    figures: Figures,
    plain: Pictures,
}

impl Renderer {
    /// `format` is that of the frames: [`Screen::format`](crate::Screen::format) or
    /// [`Canvas::FORMAT`](crate::Canvas::FORMAT).
    #[must_use]
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        let device = &gpu.device;
        let one = wgpu::BufferSize::new(size_of::<Globals>() as u64);
        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: GLOBALS_STRIDE * GLOBALS as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (globals_layout, globals_group) = group(
            device,
            &[(
                wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: true,
                    min_binding_size: one,
                },
                wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &globals,
                    offset: 0,
                    size: one,
                }),
            )],
        );
        let side = u32::from(SHADOW_MAP);
        let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::TEXTURE_BINDING;
        let shadow_map = layer(device, [side; 2], DEPTH, 1, usage);
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let (shadow_layout, shadow_group) = group(
            device,
            &[
                (
                    wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    wgpu::BindingResource::TextureView(&shadow_map),
                ),
                (
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                    wgpu::BindingResource::Sampler(&shadow_sampler),
                ),
            ],
        );
        let cubes = 1 + PROBES as u32;
        let environment = Cube::new(gpu, PROBE_SIZE, LEVELS, cubes);
        let irradiance = Cube::new(gpu, IRRADIANCE_SIZE, 1, cubes);
        let smooth = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("environment"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let cube_array = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::CubeArray,
            multisampled: false,
        };
        let (environment_view, irradiance_view) = (environment.view(), irradiance.view());
        let (environment_layout, environment_group) = group(
            device,
            &[
                (
                    cube_array,
                    wgpu::BindingResource::TextureView(&environment_view),
                ),
                (
                    cube_array,
                    wgpu::BindingResource::TextureView(&irradiance_view),
                ),
                (
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    wgpu::BindingResource::Sampler(&smooth),
                ),
            ],
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader.wgsl"),
            source: wgpu::ShaderSource::Wgsl(shader().into()),
        });
        let textures = Textures::new(gpu);
        let all = [
            Some(&globals_layout),
            Some(&shadow_layout),
            Some(&textures.layout),
            Some(&environment_layout),
        ];
        let picture = |colors: &[TextureFormat], samples, mirrored| {
            pipeline(device, &shader, "vertex", &all, colors, samples, mirrored)
        };
        let mut renderer = Self {
            format,
            picture: picture(&[format], SAMPLES, false),
            picture_layers: picture(&[HDR, HDR, HDR], SAMPLES, false),
            capture: picture(&[crate::ibl::FORMAT], 1, true),
            // It draws the shadow map, so it can't read it.
            shadow: pipeline(device, &shader, "shadow", &all[..1], &[], 1, false),
            globals,
            globals_group,
            shadow_map,
            shadow_group,
            cube: Model::new(gpu, &cube()),
            capsule: Model::new(gpu, &capsule()),
            instances: instance_buffer(device, 1024),
            figure_vertices: buffer(device, 1 << 16, BufferUsages::VERTEX),
            figure_indices: buffer(device, 1 << 16, BufferUsages::INDEX),
            textures,
            layers: None,
            post: None,
            lights: vec![],
            filter: Filter::new(gpu),
            environment,
            irradiance,
            environment_group,
            scratch: Cube::new(gpu, PROBE_SIZE, LEVELS, 1),
            capture_depth: None,
            probes: vec![],
            stale: vec![],
        };
        renderer.set_environment(gpu, None);
        renderer
    }

    /// Lights each frame from now on with `lights`, besides the sun: at most [`LIGHTS`], those
    /// nearest to the eye. They are the same for each view.
    pub fn set_lights(&mut self, lights: &[Light]) {
        self.lights = lights.to_vec();
    }

    /// The light from all around that the probes don't give: the first cube of `cube`, which
    /// this fills the smaller levels of, or the sky made in code with `None`. Probes are captured
    /// again at the next draw, as they reflect it.
    pub fn set_environment(&mut self, gpu: &Gpu, cube: Option<&Cube>) {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let source = match cube {
            Some(cube) => cube,
            None => {
                self.filter.sky(&mut encoder, &self.scratch, 0);
                &self.scratch
            }
        };
        self.filter.downsample(gpu, &mut encoder, source);
        self.filter
            .specular(gpu, &mut encoder, source, &self.environment, 0);
        self.filter
            .irradiance(gpu, &mut encoder, source, &self.irradiance, 0);
        gpu.queue.submit([encoder.finish()]);
        self.capture_probes();
    }

    /// Lights each frame from now on with `probes` too: at most [`PROBES`], the first ones, and
    /// none with a value that isn't a number. Where boxes overlap, the probes blend. A probe that
    /// is new or changed is captured at the next draw, from what that draw shows but its signs,
    /// lit by the sun, the lamps and the environment. It is the same for each view.
    pub fn set_probes(&mut self, probes: &[Probe]) {
        let probes: Vec<Probe> = probes
            .iter()
            .filter(|p| {
                p.at.is_finite() && p.low.is_finite() && p.high.is_finite() && p.fade.is_finite()
            })
            .take(PROBES)
            .copied()
            .collect();
        self.stale = (0..probes.len())
            .map(|i| {
                self.stale.get(i).copied().unwrap_or(true) || self.probes.get(i) != probes.get(i)
            })
            .collect();
        self.probes = probes;
    }

    /// Captures every probe again at the next draw, such as when what it reflects moved.
    pub fn capture_probes(&mut self) {
        self.stale.fill(true);
    }

    /// Whether a probe waits to be captured at the next draw.
    #[must_use]
    pub fn has_stale_probes(&self) -> bool {
        self.stale.contains(&true)
    }

    /// Draws `things` and `figures` into each face of the first level of cube `index` of `cube`,
    /// as seen from `view.eye`, over the sky made in code: light beyond 1, as a probe captures it.
    /// The sun and its shadows are those of `view`, which reach as far from its target as they
    /// do in a frame, the lamps are those of [`Renderer::set_lights`], and the light around is
    /// that of the environment alone.
    pub fn capture(
        &mut self,
        gpu: &Gpu,
        (cube, index): (&Cube, u32),
        view: &View,
        things: &[Thing],
        figures: &[Figure],
    ) {
        let at = view.eye;
        let drawn = self.prepare(gpu, things, &[], figures);
        let globals = globals(view, [1, 1], &self.lights, &[]);
        self.write_globals(gpu, 0, &globals);
        self.write_faces(gpu, 1, &globals, at);
        self.capture_depth(gpu, cube.size());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.shadows(&mut encoder, &drawn);
        self.record_capture(&mut encoder, &drawn, cube, index, 1);
        gpu.queue.submit([encoder.finish()]);
    }

    /// Runs `passes` on each frame after the scene, or none with `None`: the switch for post
    /// effects. Make them with [`Stages::pipeline`](crate::post::Stages::pipeline).
    ///
    /// # Errors
    /// If the passes are wrong, see [`Chain::new`](crate::post::Chain::new). Then it draws without
    /// post effects.
    pub fn set_post(&mut self, gpu: &Gpu, passes: Option<&Passes>) -> Result<(), Error> {
        self.post = None;
        if let Some(passes) = passes {
            self.post = Some(Scene::new(gpu, passes, self.format)?);
        }
        Ok(())
    }

    /// Whether it draws with post effects.
    #[must_use]
    pub fn has_post(&self) -> bool {
        self.post.is_some()
    }

    /// The order of `things` doesn't matter.
    pub fn draw(&mut self, gpu: &Gpu, frame: &Frame, view: &View, things: &[Thing]) {
        self.draw_with_signs(gpu, frame, view, things, &[]);
    }

    /// Also draws `signs`, such as a bar above a head. They have their own color, without
    /// light, shadows, haze or squares. A thing in front of a sign hides it.
    pub fn draw_with_signs(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        view: &View,
        things: &[Thing],
        signs: &[Thing],
    ) {
        self.draw_with_figures(gpu, frame, view, things, signs, &[]);
    }

    /// Sends what a frame draws to the graphics card.
    fn prepare(
        &mut self,
        gpu: &Gpu,
        things: &[Thing],
        signs: &[Thing],
        figures: &[Figure],
    ) -> Drawn {
        let mut instances = Vec::with_capacity(things.len() + signs.len() + figures.len());
        let things = parts(&mut instances, things, false);
        let signs = parts(&mut instances, signs, true);
        self.textures.forget_unused();
        let textures = &mut self.textures;
        let plain = textures.prepare(gpu, [None; 3]);
        let figures = Figures::new(figures, &mut instances, |f| {
            textures.prepare(
                gpu,
                [&f.base_color, &f.normal, &f.surface].map(Option::as_ref),
            )
        });
        let bytes: &[u8] = bytemuck::cast_slice(&instances);
        if bytes.len() as u64 > self.instances.size() {
            self.instances = instance_buffer(&gpu.device, instances.len().next_power_of_two());
        }
        gpu.queue.write_buffer(&self.instances, 0, bytes);
        write(
            gpu,
            &mut self.figure_vertices,
            bytemuck::cast_slice(&figures.vertices),
            BufferUsages::VERTEX,
        );
        write(
            gpu,
            &mut self.figure_indices,
            bytemuck::cast_slice(&figures.indices),
            BufferUsages::INDEX,
        );
        Drawn {
            things,
            signs,
            figures,
            plain,
        }
    }

    fn write_globals(&self, gpu: &Gpu, slot: usize, globals: &Globals) {
        gpu.queue.write_buffer(
            &self.globals,
            slot as u64 * GLOBALS_STRIDE,
            bytemuck::bytes_of(globals),
        );
    }

    /// The globals of the six faces of a cube seen from `at`, from `slot` on. They see the
    /// environment alone, as the probes may be what they capture.
    fn write_faces(&self, gpu: &Gpu, slot: usize, frame: &Globals, at: Vec3) {
        for face in 0..6 {
            let globals = Globals {
                picture_from_world: face_matrix(at, face),
                eye: [at.x, at.y, at.z],
                probe_count: 0,
                ..*frame
            };
            self.write_globals(gpu, slot + face, &globals);
        }
    }

    fn capture_depth(&mut self, gpu: &Gpu, size: u32) {
        if self.capture_depth.as_ref().is_none_or(|d| d.0 != size) {
            let usage = TextureUsages::RENDER_ATTACHMENT;
            let depth = layer(&gpu.device, [size; 2], DEPTH, 1, usage);
            self.capture_depth = Some((size, depth));
        }
    }

    fn shadows(&self, encoder: &mut wgpu::CommandEncoder, drawn: &Drawn) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("shadow"),
            depth_stencil_attachment: Some(cleared(&self.shadow_map, wgpu::StoreOp::Store)),
            ..Default::default()
        });
        pass.set_pipeline(&self.shadow);
        pass.set_bind_group(0, &self.globals_group, &[0]);
        self.models(&mut pass, &drawn.things, None);
        self.figures(&mut pass, &drawn.figures, false);
    }

    /// The sky, then the scene over it, into each face of cube `index` of `cube`, with the
    /// globals of six slots from `slot`. Needs [`Renderer::capture_depth`] of its size.
    fn record_capture(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        drawn: &Drawn,
        cube: &Cube,
        index: u32,
        slot: usize,
    ) {
        self.filter.sky(encoder, cube, index);
        let (_, depth) = self.capture_depth.as_ref().expect("made before");
        for face in 0..6 {
            let view = cube.face(index, face, 0);
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("capture"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(cleared(depth, wgpu::StoreOp::Discard)),
                ..Default::default()
            });
            pass.set_pipeline(&self.capture);
            let offset = u32::try_from((slot + face as usize) as u64 * GLOBALS_STRIDE)
                .expect("a few kilobytes");
            pass.set_bind_group(0, &self.globals_group, &[offset]);
            pass.set_bind_group(1, &self.shadow_group, &[]);
            pass.set_bind_group(3, &self.environment_group, &[]);
            self.models(&mut pass, &drawn.things, Some(drawn.plain));
            self.figures(&mut pass, &drawn.figures, true);
        }
    }

    /// Also draws `figures`, such as posed characters.
    pub fn draw_with_figures(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        view: &View,
        things: &[Thing],
        signs: &[Thing],
        figures: &[Figure],
    ) {
        let drawn = self.prepare(gpu, things, signs, figures);
        let mut globals = globals(view, frame.size, &self.lights, &self.probes);
        #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
        let camera = Camera::of(view, frame.size[0] as f32 / frame.size[1] as f32);
        if let Some(post) = &mut self.post {
            post.chain.prepare(gpu, frame.size, 1);
            globals.picture_from_world = camera.jittered(post.chain.jitter(0), frame.size);
        }
        self.write_globals(gpu, 0, &globals);
        let stale: Vec<usize> = (0..self.probes.len()).filter(|&i| self.stale[i]).collect();
        for &i in &stale {
            self.write_faces(gpu, 1 + 6 * i, &globals, self.probes[i].at);
        }
        if !stale.is_empty() {
            self.capture_depth(gpu, PROBE_SIZE);
        }

        if self.post.is_none() && self.layers.as_ref().is_none_or(|l| l.0 != frame.size) {
            let layer = |format| {
                let usage = TextureUsages::RENDER_ATTACHMENT;
                layer(&gpu.device, frame.size, format, SAMPLES, usage)
            };
            self.layers = Some((frame.size, layer(self.format), layer(DEPTH)));
        }
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        self.shadows(&mut encoder, &drawn);
        for &i in &stale {
            let cube = u32::try_from(i + 1).expect("a few");
            self.record_capture(&mut encoder, &drawn, &self.scratch, 0, 1 + 6 * i);
            self.filter.downsample(gpu, &mut encoder, &self.scratch);
            self.filter
                .specular(gpu, &mut encoder, &self.scratch, &self.environment, cube);
            self.filter
                .irradiance(gpu, &mut encoder, &self.scratch, &self.irradiance, cube);
        }
        self.stale.fill(false);
        {
            let [r, g, b] = SKY.map(f64::from);
            let sky = wgpu::Color { r, g, b, a: 1.0 };
            let attachment = |view, resolve, clear| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: Some(resolve),
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Discard,
                    },
                })
            };
            let resolved;
            let (colors, depth, store, picture) = match &mut self.post {
                Some(post) => {
                    resolved = post.resolved();
                    let layers = post.layers(gpu, frame.size, SAMPLES, DEPTH);
                    let colors = vec![
                        attachment(&layers.color, &resolved[0], sky),
                        attachment(&layers.normals, &resolved[1], wgpu::Color::TRANSPARENT),
                        attachment(&layers.surface, &resolved[2], wgpu::Color::TRANSPARENT),
                    ];
                    // The post passes read it.
                    (
                        colors,
                        &layers.depth,
                        wgpu::StoreOp::Store,
                        &self.picture_layers,
                    )
                }
                None => {
                    let (_, color, depth) = self.layers.as_ref().expect("made above");
                    let colors = vec![attachment(color, &frame.view, sky)];
                    (colors, depth, wgpu::StoreOp::Discard, &self.picture)
                }
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("picture"),
                color_attachments: &colors,
                depth_stencil_attachment: Some(cleared(depth, store)),
                ..Default::default()
            });
            pass.set_pipeline(picture);
            pass.set_bind_group(0, &self.globals_group, &[0]);
            pass.set_bind_group(1, &self.shadow_group, &[]);
            pass.set_bind_group(3, &self.environment_group, &[]);
            self.models(&mut pass, &drawn.things, Some(drawn.plain));
            self.figures(&mut pass, &drawn.figures, true);
            self.models(&mut pass, &drawn.signs, Some(drawn.plain));
        }
        if let Some(post) = &mut self.post {
            post.finish(gpu, &mut encoder, &camera, frame);
        }
        gpu.queue.submit([encoder.finish()]);
    }

    /// With `pictures` for a pipeline that reads them.
    fn models(&self, pass: &mut wgpu::RenderPass<'_>, parts: &[Part], pictures: Option<Pictures>) {
        if let Some(pictures) = pictures {
            pass.set_bind_group(2, self.textures.group(pictures), &[]);
        }
        pass.set_vertex_buffer(1, self.instances.slice(..));
        // A browser warns about a draw of nothing.
        for (boxes, instances) in parts.iter().filter(|(_, some)| !some.is_empty()) {
            let model = if *boxes { &self.cube } else { &self.capsule };
            pass.set_vertex_buffer(0, model.vertices.slice(..));
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..model.count, 0, instances.clone());
        }
    }

    fn figures(&self, pass: &mut wgpu::RenderPass<'_>, figures: &Figures, pictures: bool) {
        if figures.draws.is_empty() {
            return;
        }
        pass.set_vertex_buffer(0, self.figure_vertices.slice(..));
        pass.set_vertex_buffer(1, self.instances.slice(..));
        pass.set_index_buffer(self.figure_indices.slice(..), wgpu::IndexFormat::Uint32);
        for ((indices, base, instance), &set) in figures.draws.iter().zip(&figures.pictures) {
            // A browser warns about a draw of nothing.
            if indices.is_empty() {
                continue;
            }
            if pictures {
                pass.set_bind_group(2, self.textures.group(set), &[]);
            }
            pass.draw_indexed(indices.clone(), *base, *instance..instance + 1);
        }
    }
}

/// Writes `bytes` to the start of `buffer`, which first grows if they don't fit.
fn write(gpu: &Gpu, buffer: &mut wgpu::Buffer, bytes: &[u8], usage: BufferUsages) {
    if bytes.len() as u64 > buffer.size() {
        *buffer = self::buffer(&gpu.device, bytes.len().next_power_of_two(), usage);
    }
    if !bytes.is_empty() {
        gpu.queue.write_buffer(buffer, 0, bytes);
    }
}

fn buffer(device: &wgpu::Device, size: usize, usage: BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("figures"),
        size: size as u64,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Whether these are boxes, not round things, and which instances they are.
type Part = (bool, Range<u32>);

/// Adds `all` to the instances, those with the same mesh next to each other.
fn parts(instances: &mut Vec<Instance>, all: &[Thing], is_sign: bool) -> [Part; 2] {
    [true, false].map(|boxes| {
        let start = instances.len();
        let some = all
            .iter()
            .filter(|t| matches!(t.shape, Shape::Box { .. }) == boxes);
        instances.extend(some.map(|t| Instance::new(t, is_sign)));
        let count = |n| u32::try_from(n).expect("fewer things than memory holds");
        (boxes, count(start)..count(instances.len()))
    })
}

#[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
fn globals(view: &View, [width, height]: [u32; 2], lights: &[Light], probes: &[Probe]) -> Globals {
    let sun = view.to_sun.normalized().unwrap_or(Vec3::Y);
    let lamps = self::lamps(lights, view.eye);
    let mut lights = [Lamp::default(); LIGHTS];
    lights[..lamps.len()].copy_from_slice(&lamps);
    let mut boxes = [ProbeBox::default(); PROBES];
    for (b, p) in boxes.iter_mut().zip(probes) {
        *b = ProbeBox::new(p);
    }
    Globals {
        picture_from_world: view.matrix(width as f32 / height as f32),
        sun_from_world: view.sun_matrix(),
        eye: [view.eye.x, view.eye.y, view.eye.z],
        sight: view.sight,
        to_sun: [sun.x, sun.y, sun.z],
        shadow_pixel: 2.0 * view.shadows / f32::from(SHADOW_MAP),
        sky: SKY,
        lamps: u32::try_from(lamps.len()).expect("a few"),
        sun: SUN,
        probe_count: u32::try_from(probes.len().min(PROBES)).expect("a few"),
        lights,
        probes: boxes,
    }
}

fn instance_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("things"),
        size: (count * size_of::<Instance>()) as u64,
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

fn layer(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    format: TextureFormat,
    samples: u32,
    usage: TextureUsages,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("layer"),
        size: wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
        texture_binding_view_dimension: None,
    });
    texture.create_view(&Default::default())
}

fn cleared(
    view: &wgpu::TextureView,
    store: wgpu::StoreOp,
) -> wgpu::RenderPassDepthStencilAttachment<'_> {
    wgpu::RenderPassDepthStencilAttachment {
        view,
        depth_ops: Some(wgpu::Operations {
            load: wgpu::LoadOp::Clear(1.0),
            store,
        }),
        stencil_ops: None,
    }
}

/// What a shader reads, numbered from zero.
fn group(
    device: &wgpu::Device,
    parts: &[(wgpu::BindingType, wgpu::BindingResource<'_>)],
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let layout: Vec<_> = (0..)
        .zip(parts)
        .map(|(binding, (ty, _))| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: ShaderStages::VERTEX_FRAGMENT,
            ty: *ty,
            count: None,
        })
        .collect();
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &layout,
    });
    let entries: Vec<_> = (0..)
        .zip(parts)
        .map(|(binding, (_, resource))| wgpu::BindGroupEntry {
            binding,
            resource: resource.clone(),
        })
        .collect();
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &entries,
    });
    (layout, group)
}

/// How the shader finds the parts of a [`Vertex`] and an [`Instance`].
const VERTEX_BUFFERS: [wgpu::VertexBufferLayout<'static>; 2] = [
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            0 => Float32x3, 1 => Float32x3, 2 => Float32, 8 => Float32x2
        ],
    },
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Instance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            3 => Float32x3, 4 => Float32, 5 => Float32x4, 6 => Float32x3, 7 => Unorm8x4,
            9 => Float32, 10 => Float32x2
        ],
    },
];

/// Without `colors` it only writes depth, for the shadow map. With three, light, normals and the
/// surface. A `mirrored` picture, such as a face of a cube, has its triangles turn the other way.
fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    vertex: &str,
    groups: &[Option<&wgpu::BindGroupLayout>],
    colors: &[TextureFormat],
    samples: u32,
    mirrored: bool,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(vertex),
        bind_group_layouts: groups,
        immediate_size: 0,
    });
    let targets: Vec<_> = colors.iter().map(|&c| Some(c.into())).collect();
    let entry = if colors.len() > 1 {
        "fragment_layers"
    } else {
        "fragment"
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &VERTEX_BUFFERS.map(Some),
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            front_face: if mirrored {
                wgpu::FrontFace::Cw
            } else {
                wgpu::FrontFace::Ccw
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: samples,
            ..Default::default()
        },
        fragment: (!colors.is_empty()).then(|| wgpu::FragmentState {
            module: shader,
            entry_point: Some(entry),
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
    use crate::ibl::Cube;
    use kepler_math::{Quat, Transform, Vec3};
    use std::mem::offset_of;
    use wgpu::naga;

    fn parsed() -> naga::Module {
        let source = shader();
        naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)))
    }

    fn thing(shape: Shape, x: f32, squares: bool) -> Thing {
        Thing {
            shape,
            at: Transform {
                position: Vec3::X * x,
                rotation: Quat::IDENTITY,
            },
            color: [10, 20, 30],
            squares,
            material: Material::PLAIN,
            glow: 0.0,
        }
    }

    const BOX: Shape = Shape::Box {
        half: Vec3::new(1.0, 2.0, 3.0),
    };
    const BALL: Shape = Shape::Sphere { radius: 0.5 };
    const CAPSULE: Shape = Shape::Capsule {
        half: 0.7,
        radius: 0.3,
    };

    #[test]
    fn things_with_the_same_mesh_are_next_to_each_other() {
        let things = [(BALL, 0.0), (BOX, 1.0), (CAPSULE, 2.0), (BOX, 3.0)];
        let things = things.map(|(shape, x)| thing(shape, x, false));
        let signs = [thing(BALL, 4.0, false), thing(BOX, 5.0, false)];
        let mut instances = vec![];
        let first = parts(&mut instances, &things, false);
        let then = parts(&mut instances, &signs, true);
        assert_eq!(first, [(true, 0..2), (false, 2..4)]);
        assert_eq!(then, [(true, 4..5), (false, 5..6)]);
        let order: Vec<f32> = instances.iter().map(|i| i.center[0]).collect();
        assert_eq!(order, [1.0, 3.0, 0.0, 2.0, 5.0, 4.0]);
        // Nothing to draw is an empty part, not a missing one.
        let none = parts(&mut instances, &[], true);
        assert_eq!(none, [(true, 6..6), (false, 6..6)]);
    }

    #[test]
    fn each_figure_has_its_own_vertices_indices_and_instance() {
        let figure = |vertices: usize, indices: &[u32], x: f32| Figure {
            at: Transform {
                position: Vec3::X * x,
                rotation: Quat::IDENTITY,
            },
            scale: 2.0,
            positions: vec![Vec3::ZERO; vertices],
            normals: vec![Vec3::Y; vertices],
            indices: indices.into(),
            color: [10, 20, 30],
            uvs: vec![[0.5, 0.25]; vertices].into(),
            base_color: None,
            normal: None,
            material: Material::PLAIN,
            surface: None,
        };
        let mut instances = vec![Instance::new(&thing(BOX, 0.0, false), false)];
        let figures = [
            figure(3, &[0, 1, 2], 1.0),
            figure(4, &[0, 1, 2, 0, 2, 3], 2.0),
        ];
        let mut asked = 0;
        let all = Figures::new(&figures, &mut instances, |_| {
            asked += 1;
            [Some(asked), None, None]
        });
        assert_eq!(all.vertices.len(), 7);
        assert_eq!(all.vertices[6].uv, [0.5, 0.25]);
        assert_eq!(all.pictures, [[Some(1), None, None], [Some(2), None, None]]);
        assert_eq!(all.indices, [0, 1, 2, 0, 1, 2, 0, 2, 3]);
        assert_eq!(all.draws, [(0..3, 0, 1), (3..9, 3, 2)]);
        let i = &instances[2];
        assert_eq!((i.center, i.size, i.half), ([2.0, 0.0, 0.0], [2.0; 3], 0.0));
        assert_eq!(i.color, [10, 20, 30, PLAIN]);
    }

    #[test]
    fn a_shape_gives_its_mesh_the_right_size() {
        for (shape, size, half) in [
            (BOX, [1.0, 2.0, 3.0], 0.0),
            (BALL, [0.5; 3], 0.0),
            (CAPSULE, [0.3; 3], 0.7),
        ] {
            let instance = Instance::new(&thing(shape, 0.0, false), false);
            assert_eq!((instance.size, instance.half), (size, half), "{shape:?}");
        }
    }

    /// The limits are those of `fragment` in the shader.
    #[test]
    fn a_sign_is_painted_as_a_sign_even_with_squares() {
        let paint = |squares, is_sign| {
            let instance = Instance::new(&thing(BOX, 0.0, squares), is_sign);
            assert_eq!(instance.color[..3], [10, 20, 30]);
            f32::from(instance.color[3]) / 255.0
        };
        assert!(paint(true, false) > 0.75);
        assert!(paint(false, false) < 0.25);
        for squares in [true, false] {
            assert!((0.26..0.74).contains(&paint(squares, true)));
        }
    }

    #[test]
    fn the_shader_gets_a_sun_of_length_one_and_the_size_of_a_shadow_pixel() {
        let view = View {
            eye: Vec3::new(1.0, 2.0, 3.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::new(0.0, 0.0, 5.0),
            shadows: 1024.0,
            sight: 70.0,
        };
        let globals = globals(&view, [400, 200], &[], &[]);
        assert_eq!(globals.picture_from_world, view.matrix(2.0));
        assert_eq!(globals.to_sun, [0.0, 0.0, 1.0]);
        assert_eq!((globals.eye, globals.sight), ([1.0, 2.0, 3.0], 70.0));
        // 2048 m on 2048 pixels.
        assert_eq!(globals.shadow_pixel, 1.0);
        // A view without a sun has it straight above.
        let dark = View {
            to_sun: Vec3::ZERO,
            ..view
        };
        assert_eq!(
            super::globals(&dark, [1, 1], &[], &[]).to_sun,
            [0.0, 1.0, 0.0]
        );
    }

    /// The members of a struct in the shader.
    fn members<'m>(module: &'m naga::Module, name: &str) -> (&'m [naga::StructMember], u32) {
        let mut types = module.types.iter().map(|(_, ty)| ty);
        let ty = types.find(|ty| ty.name.as_deref() == Some(name)).unwrap();
        match &ty.inner {
            naga::TypeInner::Struct { members, span } => (members, *span),
            other => panic!("{name} is {other:?}"),
        }
    }

    #[test]
    fn the_shader_finds_the_globals_where_they_are() {
        let module = parsed();
        let (members, span) = members(&module, "Globals");
        let found: Vec<_> = members
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
            .collect();
        let expected = [
            (
                "picture_from_world",
                offset_of!(Globals, picture_from_world),
            ),
            ("sun_from_world", offset_of!(Globals, sun_from_world)),
            ("eye", offset_of!(Globals, eye)),
            ("sight", offset_of!(Globals, sight)),
            ("to_sun", offset_of!(Globals, to_sun)),
            ("shadow_pixel", offset_of!(Globals, shadow_pixel)),
            ("sky", offset_of!(Globals, sky)),
            ("lamps", offset_of!(Globals, lamps)),
            ("sun", offset_of!(Globals, sun)),
            ("probe_count", offset_of!(Globals, probe_count)),
            ("lights", offset_of!(Globals, lights)),
            ("probes", offset_of!(Globals, probes)),
        ];
        assert_eq!(found, expected);
        assert_eq!(span as usize, size_of::<Globals>());
        let (probe, span) = self::members(&module, "ProbeBox");
        let found: Vec<_> = probe
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
            .collect();
        let expected = [
            ("low", offset_of!(ProbeBox, low)),
            ("fade", offset_of!(ProbeBox, fade)),
            ("high", offset_of!(ProbeBox, high)),
            ("at", offset_of!(ProbeBox, at)),
        ];
        assert_eq!(found, expected);
        assert_eq!(span as usize, size_of::<ProbeBox>());
        let (lamp, span) = self::members(&module, "Lamp");
        let found: Vec<_> = lamp
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
            .collect();
        let expected = [
            ("at", offset_of!(Lamp, at)),
            ("reach", offset_of!(Lamp, reach)),
            ("color", offset_of!(Lamp, color)),
            ("scale", offset_of!(Lamp, scale)),
            ("toward", offset_of!(Lamp, toward)),
            ("offset", offset_of!(Lamp, offset)),
        ];
        assert_eq!(found, expected);
        assert_eq!(span as usize, size_of::<Lamp>());
        // As many as the shader has room for.
        let lights = members.iter().find(|m| m.name.as_deref() == Some("lights"));
        let room = &module.types[lights.unwrap().ty].inner;
        let size = naga::ArraySize::Constant((LIGHTS as u32).try_into().unwrap());
        assert!(
            matches!(room, naga::TypeInner::Array { size: s, .. } if *s == size),
            "{room:?}"
        );
        let probes = members.iter().find(|m| m.name.as_deref() == Some("probes"));
        let room = &module.types[probes.unwrap().ty].inner;
        let size = naga::ArraySize::Constant((PROBES as u32).try_into().unwrap());
        assert!(
            matches!(room, naga::TypeInner::Array { size: s, .. } if *s == size),
            "{room:?}"
        );
    }

    fn lamp(x: f32, strength: f32) -> Light {
        Light {
            at: Vec3::X * x,
            color: [255, 255, 255],
            strength,
            reach: 5.0,
            beam: Beam::Around,
        }
    }

    #[test]
    fn a_frame_has_the_lamps_nearest_to_the_eye_and_none_that_give_no_light() {
        let mut lights: Vec<Light> = (0..12u8).map(|i| lamp(f32::from(i) - 1.5, 1.0)).collect();
        lights.push(lamp(0.0, 0.0));
        lights.push(Light {
            reach: 0.0,
            ..lamp(0.0, 1.0)
        });
        lights.push(Light {
            color: [0; 3],
            ..lamp(0.0, 1.0)
        });
        lights.push(lamp(f32::NAN, 1.0));
        let chosen = lamps(&lights, Vec3::ZERO);
        let xs: Vec<f32> = chosen.iter().map(|l| l.at[0]).collect();
        // At the same distance, the order given.
        assert_eq!(xs, [-0.5, 0.5, -1.5, 1.5, 2.5, 3.5, 4.5, 5.5]);
        let globals = globals(&VIEW, [1, 1], &lights, &[]);
        assert_eq!(globals.lamps, 8);
        assert_eq!(globals.lights[..], chosen[..]);
        let few = super::globals(&VIEW, [1, 1], &lights[..2], &[]);
        assert_eq!(few.lamps, 2);
        assert_eq!(few.lights[2..], [Lamp::default(); LIGHTS - 2]);
    }

    #[test]
    fn a_lamp_is_linear_light_and_its_cone_is_full_inside_and_dark_outside() {
        let bulb = Lamp::new(&Light {
            color: [255, 0, 128],
            strength: 2.0,
            ..lamp(1.0, 1.0)
        });
        let pi = std::f32::consts::PI;
        assert_eq!(bulb.color[..2], [2.0 * pi, 0.0]);
        assert!((bulb.color[2] - 2.0 * pi * linear(128)).abs() < 1e-6);
        assert!((linear(128) - 0.2195).abs() < 1e-3, "{}", linear(128));
        // All around: the cone gives 1 everywhere.
        assert_eq!((bulb.scale, bulb.offset), (0.0, 1.0));
        let spot = Lamp::new(&Light {
            beam: Beam::Cone {
                toward: Vec3::new(0.0, -2.0, 0.0),
                inner: 0.2,
                outer: 0.5,
            },
            ..lamp(1.0, 1.0)
        });
        assert_eq!(spot.toward, [0.0, -1.0, 0.0]);
        // As the shader computes it, at an angle from the middle of the cone.
        let cone = |angle: f32| (angle.cos() * spot.scale + spot.offset).clamp(0.0, 1.0);
        assert_eq!(cone(0.0), 1.0);
        assert!(cone(0.19) >= 1.0 - 1e-5);
        assert!(cone(0.35) > 0.1 && cone(0.35) < 0.9, "{}", cone(0.35));
        assert!(cone(0.51) <= 1e-5);
        // An inner angle beyond the outer one, and no way: a hard edge, down.
        let odd = Lamp::new(&Light {
            beam: Beam::Cone {
                toward: Vec3::ZERO,
                inner: 1.0,
                outer: 0.5,
            },
            strength: -1.0,
            ..lamp(1.0, 1.0)
        });
        assert_eq!(odd.toward, [0.0, -1.0, 0.0]);
        assert_eq!(odd.color, [0.0; 3]);
        assert!(odd.scale.is_finite() && odd.offset.is_finite());
    }

    #[test]
    fn a_narrow_cone_is_full_on_its_axis_and_one_of_no_width_has_a_hard_edge() {
        let spot = |inner: f32, outer: f32| {
            let l = Lamp::new(&Light {
                beam: Beam::Cone {
                    toward: -Vec3::Y,
                    inner,
                    outer,
                },
                ..lamp(1.0, 1.0)
            });
            move |angle: f32| (angle.cos() * l.scale + l.offset).clamp(0.0, 1.0)
        };
        let narrow = spot(0.005, 0.01);
        assert_eq!(narrow(0.0), 1.0);
        assert!(narrow(0.004) > 0.99, "{}", narrow(0.004));
        assert!(narrow(0.0075) > 0.1 && narrow(0.0075) < 0.9);
        assert_eq!(narrow(0.011), 0.0);
        let hard = spot(0.1, 0.1);
        assert_eq!((hard(0.0), hard(0.09), hard(0.11)), (1.0, 1.0, 0.0));
    }

    #[test]
    fn a_material_reaches_the_shader_between_0_and_1() {
        let mut t = thing(BALL, 0.0, false);
        assert_eq!(Instance::new(&t, false).material, [0.5, 0.0]);
        t.material = Material::metal(0.25);
        assert_eq!(Instance::new(&t, false).material, [0.25, 1.0]);
        t.material = Material {
            roughness: f32::NAN,
            metalness: 3.0,
        };
        assert_eq!(Instance::new(&t, false).material, [0.0, 1.0]);
        t.material = Material::dielectric(-1.0);
        assert_eq!(Instance::new(&t, false).material, [0.0, 0.0]);
        assert_eq!(Material::default(), Material::PLAIN);
    }

    #[test]
    fn the_shader_finds_the_parts_of_a_vertex_and_a_thing() {
        let [vertex, instance] = VERTEX_BUFFERS;
        let offsets = |buffer: &wgpu::VertexBufferLayout<'_>| -> Vec<usize> {
            buffer
                .attributes
                .iter()
                .map(|a| a.offset as usize)
                .collect()
        };
        assert_eq!(
            offsets(&vertex),
            [
                offset_of!(Vertex, position),
                offset_of!(Vertex, normal),
                offset_of!(Vertex, end),
                offset_of!(Vertex, uv)
            ]
        );
        assert_eq!(
            offsets(&instance),
            [
                offset_of!(Instance, center),
                offset_of!(Instance, half),
                offset_of!(Instance, rotation),
                offset_of!(Instance, size),
                offset_of!(Instance, color),
                offset_of!(Instance, glow),
                offset_of!(Instance, material)
            ]
        );
        // The shader takes as many numbers for each as we give.
        let module = parsed();
        let (members, _) = members(&module, "Input");
        let given: Vec<_> = vertex
            .attributes
            .iter()
            .chain(instance.attributes)
            .collect();
        assert_eq!(members.len(), given.len());
        for (member, given) in members.iter().zip(given) {
            let Some(naga::Binding::Location { location, .. }) = member.binding else {
                panic!("{member:?}");
            };
            assert_eq!(location, given.shader_location, "{:?}", member.name);
            let taken = module.types[member.ty].inner.components().unwrap_or(1);
            let numbers = match given.format {
                wgpu::VertexFormat::Float32 => 1,
                wgpu::VertexFormat::Float32x2 => 2,
                wgpu::VertexFormat::Float32x3 => 3,
                wgpu::VertexFormat::Float32x4 | wgpu::VertexFormat::Unorm8x4 => 4,
                other => panic!("{other:?}"),
            };
            assert_eq!(taken, numbers, "{:?}", member.name);
        }
    }

    const VIEW: View = View {
        eye: Vec3::ZERO,
        target: Vec3::Z,
        angle: 1.0,
        to_sun: Vec3::Y,
        shadows: 10.0,
        sight: 100.0,
    };

    /// wgpu checks each call, also on a device that draws nothing, such as on CI.
    #[test]
    fn the_calls_to_wgpu_are_valid() {
        let gpu = Gpu::noop();
        let view = View {
            eye: Vec3::new(0.0, 5.0, 5.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        };
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        // More than there was room for.
        let things: Vec<_> = (0..3000)
            .map(|i| thing([BOX, BALL, CAPSULE][i % 3], 0.0, i % 2 == 0))
            .collect();
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        renderer.draw_with_signs(&gpu, &canvas.frame(), &view, &things, &things[..2]);
        // More vertices than there was room for, and a figure without triangles.
        let figure = |vertices: usize| Figure {
            at: Transform::default(),
            scale: 1.0,
            positions: vec![Vec3::ZERO; vertices],
            normals: vec![Vec3::Y; vertices],
            indices: (0..u32::try_from(vertices).unwrap()).collect(),
            color: [1, 2, 3],
            uvs: vec![[0.0; 2]; vertices].into(),
            base_color: None,
            normal: None,
            material: Material::PLAIN,
            surface: None,
        };
        // A picture of odd size, shared by two figures, and one without.
        let picture = crate::Texture {
            size: [3, 5],
            rgba: vec![200; 4 * 15].into(),
        };
        let textured = Figure {
            base_color: Some(picture.clone()),
            normal: Some(picture.clone()),
            surface: Some(picture.clone()),
            material: Material::metal(0.1),
            ..figure(3)
        };
        let figures = [figure(30_000), figure(0), textured.clone(), textured];
        // More lamps than a frame has, of both kinds.
        let lights: Vec<Light> = (0..10u8)
            .map(|i| Light {
                at: Vec3::new(f32::from(i), 1.0, 0.0),
                color: [255, 200, 100],
                strength: 1.0,
                reach: 4.0,
                beam: if i % 2 == 0 {
                    Beam::Around
                } else {
                    Beam::Cone {
                        toward: -Vec3::Y,
                        inner: 0.3,
                        outer: 0.6,
                    }
                },
            })
            .collect();
        renderer.set_lights(&lights);
        renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &things, &[], &figures);
        // Each picture once for each of its kinds, and a group for plain things and one for the
        // pictures.
        assert_eq!(renderer.textures.count(), (3, 2));
        drop((figures, picture));
        renderer.draw(&gpu, &canvas.frame(), &view, &[]);
        assert_eq!(
            renderer.textures.count(),
            (0, 1),
            "nobody holds the picture any more"
        );
        // Another size needs other layers.
        let small = crate::Canvas::new(&gpu, [16, 16]);
        renderer.draw(&gpu, &small.frame(), &view, &[]);
        assert_eq!(small.frame().size(), [16, 16]);
        assert_eq!(canvas.read(&gpu).unwrap().len(), 64 * 32 * 4);
    }

    /// The scene's layers, the chain and the present pass, also on CI.
    #[test]
    fn the_calls_to_wgpu_are_valid_with_post_effects() {
        use crate::post::{COLOR, Kernel, NORMALS};
        let gpu = Gpu::noop();
        let view = View {
            eye: Vec3::new(0.0, 5.0, 5.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        };
        let mut passes = Passes {
            jitter: true,
            ..Passes::default()
        };
        passes.blur(COLOR, COLOR, &Kernel::gaussian(2, 1.0));
        passes.edges(NORMALS, "edges", crate::post::Edges::Direction);
        passes.motion("motion");
        passes.accumulate(COLOR, "motion", "gathered", 0.2, true);
        passes.copy("gathered", COLOR, 1.0);
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.set_post(&gpu, Some(&passes)).unwrap();
        assert!(renderer.has_post());
        let things = [thing(BOX, 0.0, true), thing(BALL, 1.0, false)];
        for size in [[64, 32], [64, 32], [16, 16]] {
            let canvas = crate::Canvas::new(&gpu, size);
            renderer.draw_with_signs(&gpu, &canvas.frame(), &view, &things, &things[..1]);
        }
        renderer.set_post(&gpu, None).unwrap();
        assert!(!renderer.has_post());
        let canvas = crate::Canvas::new(&gpu, [8, 8]);
        renderer.draw(&gpu, &canvas.frame(), &view, &things);
    }

    /// Probes, a capture into a cube of any size and an environment of one's own, also on CI.
    #[test]
    fn the_calls_to_wgpu_are_valid_with_probes() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [32, 32]);
        let things = [thing(BOX, 0.0, true), thing(BALL, 1.0, false)];
        let room = Probe::room(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 3.0, 2.0), 0.5);
        // More than a frame has.
        renderer.set_probes(&[room; PROBES + 2]);
        assert_eq!(renderer.probes.len(), PROBES);
        renderer.draw_with_signs(&gpu, &canvas.frame(), &VIEW, &things, &things[..1]);
        assert!(!renderer.has_stale_probes());
        // Odd sizes, and a cube of several.
        let cube = Cube::new(&gpu, 24, 3, 2);
        let inside = View {
            eye: Vec3::Y,
            ..VIEW
        };
        renderer.capture(&gpu, (&cube, 1), &inside, &things, &[]);
        let small = Cube::new(&gpu, 8, 9, 1);
        assert_eq!(small.levels(), 4);
        small.paint(&gpu, 0, |d| [d.x.abs(), d.y.abs(), 1.0]);
        renderer.capture(&gpu, (&small, 0), &inside, &things, &[]);
        renderer.set_environment(&gpu, Some(&cube));
        assert!(renderer.has_stale_probes(), "they reflect the environment");
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
        renderer.set_environment(&gpu, None);
        renderer.set_probes(&[]);
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
        assert!(!renderer.has_stale_probes());
    }

    /// A probe is captured when it is new or changed, or when asked, not each frame.
    #[test]
    fn a_probe_is_captured_again_only_when_it_changes_or_when_asked() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [8, 8]);
        let a = Probe::room(Vec3::ZERO, Vec3::new(2.0, 2.0, 2.0), 0.5);
        let b = Probe::room(Vec3::new(1.0, 1.0, 1.0), Vec3::new(3.0, 3.0, 3.0), 0.5);
        renderer.set_probes(&[a, b]);
        assert_eq!(renderer.stale, [true, true]);
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &[]);
        assert_eq!(renderer.stale, [false, false]);
        renderer.set_probes(&[a, b]);
        assert_eq!(renderer.stale, [false, false]);
        renderer.set_probes(&[a, Probe { fade: 1.0, ..b }, a]);
        assert_eq!(renderer.stale, [false, true, true]);
        renderer.draw(&gpu, &canvas.frame(), &VIEW, &[]);
        renderer.capture_probes();
        assert_eq!(renderer.stale, [true; 3]);
        // One that isn't a number is left out.
        let broken = Probe {
            at: Vec3::new(f32::NAN, 0.0, 0.0),
            ..a
        };
        let unfaded = Probe {
            fade: f32::NAN,
            ..a
        };
        renderer.set_probes(&[broken, b, unfaded]);
        assert_eq!(renderer.probes, [b]);
        let g = globals(&VIEW, [1, 1], &[], &renderer.probes);
        assert_eq!(g.probe_count, 1);
        assert_eq!(g.probes[0], ProbeBox::new(&b));
        assert_eq!(g.probes[1], ProbeBox::default());
    }

    /// Also on a machine without a graphics card, where nothing else reads the shader. Arrays of
    /// cubes are all it needs beyond the least, and WebGPU has them.
    #[test]
    fn the_shader_is_valid() {
        let module = parsed();
        let needs = naga::valid::Capabilities::CUBE_ARRAY_TEXTURES;
        naga::valid::Validator::new(Default::default(), needs)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&shader())));
    }
}
