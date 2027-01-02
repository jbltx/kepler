use crate::cluster::{Binner, Grid};
use crate::cull::{Batch, Culler, split_cost};
use crate::cull::{EARLY, LATE, PYRAMID, SCENE_EARLY};
use crate::ibl::{Cube, Filter, IRRADIANCE_SIZE, LEVELS, PROBE_SIZE, PROBES, ProbeBox};
use crate::light::lamps;
use crate::mesh::{Mesh, Paint, Point, capsule, cube};
use crate::post::{Camera, Passes, scene::Scene};
use crate::shadow::{Atlas, CASTER_STRIDE, Plan, ShadowBudget, seen};
use crate::skin::Skinner;
use crate::stats::{Meter, Stats, bytes};
use crate::texture::{Look, Set, Textures};
use crate::view::{Matrix, face_matrix};
use crate::{
    Alpha, Error, Figure, Frame, Gpu, Light, Material, Probe, Shape, Texture, Thing, Topology, View,
};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;
use wgpu::util::DeviceExt;
use wgpu::{BufferUsages, ShaderStages, TextureFormat, TextureUsages};

const DEPTH: TextureFormat = TextureFormat::Depth32Float;
/// Light that isn't limited to 1, for post effects.
const HDR: TextureFormat = TextureFormat::Rgba16Float;
/// Smooth edges, unless a game chooses other samples. Every graphics card can do 4.
const SAMPLES: u32 = 4;
/// What [`Renderer::set_samples`] may choose from, the most first.
const SAMPLE_COUNTS: [u32; 4] = [8, 4, 2, 1];
/// Linear light.
const SKY: [f32; 3] = [0.50, 0.63, 0.78];
/// The light of the sun on a surface that faces it, over π: what a white matt surface gives back.
const SUN: [f32; 3] = [1.15, 1.08, 0.96];

/// The shader, the BRDF that it calls and the BRDF's table, the light around, the clusters,
/// the area lights if `areas`, and the shadows.
fn shader(areas: bool) -> String {
    format!(
        "const PROBES: u32 = {PROBES}u;\nconst LEVELS: u32 = {LEVELS}u;\n{}{}{}{}{}{}{}",
        crate::brdf::wgsl(3, 3),
        include_str!("brdf.wgsl"),
        include_str!("ibl.wgsl"),
        crate::cluster::wgsl(),
        crate::area::shader(areas),
        crate::shadow::wgsl(),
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
    eye: [f32; 3],
    sight: f32,
    to_sun: [f32; 3],
    /// The first of the sun's cascades, or [`NONE`](crate::shadow::NONE).
    sun_shadow: u32,
    sky: [f32; 3],
    /// How many of `probes` there are.
    probe_count: u32,
    sun: [f32; 3],
    pad: u32,
    /// The lamps of the frame and its clusters.
    grid: Grid,
    probes: [ProbeBox; PROBES],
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

/// What a pipeline draws into.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    /// The frame.
    Picture,
    /// The layers of post effects: light beyond 1, normals, roughness and metalness.
    Layers,
    /// A face of a cube: light beyond 1, one sample, mirrored.
    Capture,
}

/// What differs between the pipelines that draw figures. Things have the default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
struct Variant {
    topology: Topology,
    /// No triangle is culled.
    double_sided: bool,
    /// Alpha blends with what is behind, and depth isn't written.
    blend: bool,
}

impl Variant {
    fn of(figure: &Figure) -> Self {
        Self {
            topology: figure.topology,
            double_sided: figure.double_sided,
            blend: figure.alpha == Alpha::Blend,
        }
    }
}

/// Figures that share a mesh and a material on the graphics card: one instanced draw.
struct Draw {
    indices: Range<u32>,
    /// Its first vertex, and how many it has.
    base: i32,
    vertices: u32,
    /// The index of its figure in the frame, if that has a skin: its mesh is then on the card.
    skin: Option<usize>,
    /// Which of [`Figures::sources`] holds its mesh.
    source: usize,
    /// One for each figure, next to each other.
    instances: Range<u32>,
    /// Its pictures and their samplers.
    set: Set,
    /// Where its [`Look`] is.
    look: u32,
    variant: Variant,
    /// Its mask may cut holes, so its depth needs the pictures.
    cutout: bool,
}

/// The meshes of the [`Figure`]s of a frame without a skin, one after the other. The indices of each
/// count from its first vertex. Figures with the same mesh and material share it.
#[derive(Default)]
struct Figures {
    points: Vec<Point>,
    paint: Vec<Paint>,
    indices: Vec<u32>,
    /// Those that blend last, the farthest from the eye first, as each shows what is behind it.
    draws: Vec<Draw>,
    /// The buffers that the draws read, once they are on the card.
    sources: Vec<Source>,
}

/// The buffers of a mesh on the graphics card, or of several, one after the other.
pub(crate) struct Source {
    /// Its [`Point`]s from this byte on.
    pub points: (wgpu::Buffer, u64),
    pub paint: wgpu::Buffer,
    pub indices: wgpu::Buffer,
}

impl Source {
    fn bind(&self, pass: &mut wgpu::RenderPass<'_>) {
        let (points, at) = &self.points;
        pass.set_vertex_buffer(0, points.slice(*at..));
        pass.set_vertex_buffer(2, self.paint.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
    }
}

/// Which part of [`Figures::points`] and of [`Figures::indices`] goes into one buffer.
#[derive(Debug, Default, PartialEq)]
struct Page {
    points: Range<usize>,
    indices: Range<usize>,
}

/// Spreads the meshes of `draws` without a skin over pages of at most `most` bytes for each
/// buffer, and makes each draw count from the start of its page. A mesh stays whole.
///
/// # Errors
/// If a mesh alone is larger. Its draw is then empty, and the others stay.
fn pages(draws: &mut [Draw], most: u64) -> (Vec<Page>, Result<(), String>) {
    let mut said = Ok(());
    let mut pages: Vec<Page> = vec![];
    let mut plain: Vec<&mut Draw> = draws
        .iter_mut()
        .filter(|d| d.skin.is_none() && !d.indices.is_empty())
        .collect();
    // As the meshes lie: the blends were sorted.
    plain.sort_by_key(|d| d.indices.start);
    // Of the two parts of a vertex, the larger.
    let vertex = size_of::<Paint>().max(size_of::<Point>()) as u64;
    for draw in plain {
        #[allow(clippy::cast_sign_loss)] // It counts vertices.
        let first = draw.base as usize;
        let points = first..first + draw.vertices as usize;
        let indices = draw.indices.start as usize..draw.indices.end as usize;
        let bytes = (points.len() as u64 * vertex).max(indices.len() as u64 * 4);
        if let Err(why) = over("a mesh", bytes, most) {
            draw.indices = 0..0;
            said = Err(why);
            continue;
        }
        let fits = pages.last().is_some_and(|p| {
            (points.end - p.points.start) as u64 * vertex <= most
                && (indices.end - p.indices.start) as u64 * 4 <= most
        });
        if !fits {
            pages.push(Page {
                points: points.start..points.start,
                indices: indices.start..indices.start,
            });
        }
        draw.source = pages.len() - 1;
        let page = pages.last_mut().expect("pushed above");
        page.points.end = points.end;
        page.indices.end = indices.end;
        let count = |n: usize| u32::try_from(n).expect("fewer indices than memory holds");
        draw.base = i32::try_from(points.start - page.points.start).expect("as above");
        draw.indices =
            count(indices.start - page.indices.start)..count(indices.end - page.indices.start);
    }
    (pages, said)
}

/// Whether `what` of `bytes` fits a buffer of at most `most`.
///
/// # Errors
/// That it doesn't, with the limit, for a person.
pub(crate) fn over(what: &str, bytes: u64, most: u64) -> Result<(), String> {
    if bytes <= most {
        return Ok(());
    }
    Err(format!(
        "{what} needs a buffer of {bytes} bytes, and this graphics card allows at most {most}"
    ))
}

/// What a figure needs from its draw, besides its own instance.
struct Alike<'f> {
    figure: &'f Figure,
    /// Its index among the figures of the frame, which finds its look.
    index: usize,
    set: Set,
    look: Look,
    variant: Variant,
    /// Whether it may cast shadows.
    casts: bool,
}

impl Alike<'_> {
    /// Whether `other` can be drawn as another instance of this one: the same vertices, indices,
    /// pictures, look and pipeline. Blends never are: each is sorted by its own distance.
    fn shares(&self, other: &Alike<'_>) -> bool {
        let (a, b) = (self.figure, other.figure);
        fn same<T: PartialEq>(a: &Arc<[T]>, b: &Arc<[T]>) -> bool {
            Arc::ptr_eq(a, b) || a[..] == b[..]
        }
        !self.variant.blend
            && a.skin.is_none()
            && b.skin.is_none()
            && self.casts == other.casts
            && self.variant == other.variant
            && self.set == other.set
            && self.look == other.look
            && same(&a.indices, &b.indices)
            && same(&a.positions, &b.positions)
            && same(&a.normals, &b.normals)
            && same(&a.uvs, &b.uvs)
            && same(&a.uvs1, &b.uvs1)
            && same(&a.colors, &b.colors)
    }

    /// What two figures must have alike to share a draw, cheap to compare: a key to find others.
    fn key(&self) -> (Variant, Set, bool, [usize; 5]) {
        let f = self.figure;
        let lengths = [
            f.positions.len(),
            f.indices.len(),
            f.uvs.len(),
            f.uvs1.len(),
            f.colors.len(),
        ];
        (self.variant, self.set, self.casts, lengths)
    }
}

/// Each group of figures that share a draw, in the order of their first figure. The instances of
/// a group draw before the next group, so a figure may draw before one that came earlier: of two
/// opaque surfaces at exactly the same depth, the one drawn first shows. Such surfaces flicker
/// anyway as they move; one that must show over another, such as a decal, needs a depth bias.
///
/// A blend shares with none, so it is never compared: `shares` runs only for those that don't
/// blend and have the same key.
fn grouped<'f>(
    kinds: impl Iterator<Item = Alike<'f>>,
    instanced: bool,
    mut shares: impl FnMut(&Alike<'f>, &Alike<'f>) -> bool,
) -> Vec<(Alike<'f>, Vec<&'f Figure>)> {
    let mut groups: Vec<(Alike<'f>, Vec<&'f Figure>)> = vec![];
    let mut found: BTreeMap<(Variant, Set, bool, [usize; 5]), Vec<usize>> = BTreeMap::new();
    for kind in kinds {
        let figure = kind.figure;
        // Each skin has its own pose, so a figure with one is alone in its draw.
        if !instanced || kind.variant.blend || figure.skin.is_some() {
            groups.push((kind, vec![figure]));
            continue;
        }
        let same = found.entry(kind.key()).or_default();
        match same.iter().copied().find(|&g| shares(&groups[g].0, &kind)) {
            Some(g) => groups[g].1.push(figure),
            None => {
                same.push(groups.len());
                groups.push((kind, vec![figure]));
            }
        }
    }
    groups
}

impl Figures {
    /// Adds an instance and a sphere around it for each figure, those of a draw next to each
    /// other, and sends their pictures that are new. Without `instanced`, each figure is a draw.
    /// The figures of `casting` may cast shadows and those of `shown` don't. They never share a
    /// draw, and the instances of those that cast come first. The figures of `shown` count on
    /// after those of `casting`, as their looks do. The opaque draws keep the order of [`grouped`].
    /// `sphere` gives [`Figure::own_sphere`]. The mesh of a figure with a skin stays out: the card
    /// has it.
    #[allow(clippy::too_many_arguments)] // Two lists in, two out, and how.
    fn new(
        mut sphere: impl FnMut(&Figure) -> (Option<Vec3>, f32),
        casting: &[Figure],
        shown: &[Figure],
        instances: &mut Vec<Instance>,
        bounds: &mut Vec<(Vec3, f32)>,
        eye: Vec3,
        instanced: bool,
        mut pictures: impl FnMut(&Figure) -> Set,
    ) -> Self {
        let kinds = casting
            .iter()
            .chain(shown)
            .enumerate()
            .map(|(index, figure)| {
                debug_assert_eq!(figure.positions.len(), figure.normals.len());
                debug_assert!(figure.uvs.is_empty() || figure.uvs.len() == figure.positions.len());
                Alike {
                    figure,
                    index,
                    set: pictures(figure),
                    look: Look::of(figure),
                    variant: Variant::of(figure),
                    casts: index < casting.len(),
                }
            });
        let groups = grouped(kinds, instanced, |a, b| a.shares(b));
        let count = |n: usize| u32::try_from(n).expect("fewer vertices than memory holds");
        let mut all = Self::default();
        let mut far = vec![];
        for (kind, members) in &groups {
            let figure = kind.figure;
            let base = i32::try_from(all.points.len()).expect("fewer vertices than memory holds");
            let start = count(all.indices.len());
            let skinned = figure.skin.is_some();
            if !skinned {
                let points = figure.positions.iter().zip(figure.normals.iter());
                all.points.extend(points.map(|(&p, &n)| Point::new(p, n)));
                let paint = (0..figure.positions.len()).map(|v| Paint::of(figure, v));
                all.paint.extend(paint);
                all.indices.extend(figure.indices.iter());
            }
            let indices = if skinned {
                0..count(figure.indices.len())
            } else {
                start..count(all.indices.len())
            };
            let first = count(instances.len());
            instances.extend(members.iter().map(|f| Instance::figure(f)));
            // The members share their positions: one pass over them serves all.
            let sphere = sphere(figure);
            bounds.extend(members.iter().map(|f| f.placed(sphere)));
            all.draws.push(Draw {
                indices,
                base: if skinned { 0 } else { base },
                vertices: count(figure.positions.len()),
                skin: skinned.then_some(kind.index),
                source: 0,
                instances: first..count(instances.len()),
                set: kind.set,
                look: Textures::offset(Some(kind.index)),
                variant: kind.variant,
                cutout: matches!(figure.alpha, Alpha::Mask { .. }),
            });
            // A blend is alone in its draw. Only blends need how far they are.
            far.push(if kind.variant.blend {
                distance(figure, eye)
            } else {
                0.0
            });
        }
        // A stable sort: the others keep their order, and so do blends as far away.
        let mut order: Vec<usize> = (0..all.draws.len()).collect();
        order.sort_by(|&a, &b| {
            let blend = |i: usize| all.draws[i].variant.blend;
            let farther_first = || {
                if blend(a) {
                    far[b].total_cmp(&far[a])
                } else {
                    std::cmp::Ordering::Equal
                }
            };
            blend(a).cmp(&blend(b)).then_with(farther_first)
        });
        let mut draws: Vec<Option<Draw>> = all.draws.into_iter().map(Some).collect();
        all.draws = order.into_iter().filter_map(|i| draws[i].take()).collect();
        all
    }
}

/// How far the middle of a figure's box is from `eye`, squared. A skinned figure's box is that of
/// its posed vertices, moved on the processor: blends are few, and their order follows the pose.
fn distance(figure: &Figure, eye: Vec3) -> f32 {
    let posed;
    let positions = if figure.skin.is_some() {
        posed = figure.skinned();
        &posed.positions
    } else {
        &figure.positions
    };
    let mut points = positions.iter();
    let Some(&first) = points.next() else {
        return (figure.at.position - eye).length_squared();
    };
    let (low, high) = points.fold((first, first), |(low, high), &p| {
        (
            Vec3::new(low.x.min(p.x), low.y.min(p.y), low.z.min(p.z)),
            Vec3::new(high.x.max(p.x), high.y.max(p.y), high.z.max(p.z)),
        )
    });
    let middle = figure.at.apply((low + high) * (0.5 * figure.scale));
    (middle - eye).length_squared()
}

/// A mesh on the graphics card.
struct Model {
    points: wgpu::Buffer,
    paint: wgpu::Buffer,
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
            points: buffer(bytemuck::cast_slice(&mesh.points), BufferUsages::VERTEX),
            paint: buffer(bytemuck::cast_slice(&mesh.paint), BufferUsages::VERTEX),
            indices: buffer(bytemuck::cast_slice(&mesh.indices), BufferUsages::INDEX),
            count: u32::try_from(mesh.indices.len()).expect("a small mesh"),
        }
    }
}

/// Whether the graphics card culls the figures that don't blend, against the view and the depth
/// of what was visible in the last frame. See [`Renderer::set_culling`].
///
/// Off by default: on an M1 Max, `Auto` still made the street of the render samples slower than
/// drawing it in one pass, see #755.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Culling {
    /// Every figure is drawn, in one pass.
    #[default]
    Off,
    /// Only where hiding the figures may pay for a second pass of the scene, and not for a while
    /// after the card said that it didn't.
    Auto,
    /// In each frame with such figures, as a test needs.
    Always,
}

pub struct Renderer {
    format: TextureFormat,
    /// Without the code of area lights: no pixel pays for it in a frame that has none.
    shader: wgpu::ShaderModule,
    /// With it, made the first time a frame has an area light.
    area_shader: Option<wgpu::ShaderModule>,
    /// Of the pipelines that draw pictures, not shadows.
    layout: wgpu::PipelineLayout,
    /// For each target, the default variant and those that the figures drawn so far needed.
    pipelines: BTreeMap<(Target, Variant), wgpu::RenderPipeline>,
    /// The same with `area_shader`.
    area_pipelines: BTreeMap<(Target, Variant), wgpu::RenderPipeline>,
    /// For the first pass of culling, which shades nothing: of each variant that it drew, and
    /// whether the mask of the figure may cut holes.
    depth_pipelines: BTreeMap<(Variant, bool), wgpu::RenderPipeline>,
    /// Whether the lamps of the last frame or capture have an area light, so that it draws with
    /// `area_pipelines`.
    pub(crate) has_areas: bool,
    shadow: wgpu::RenderPipeline,
    /// For the shadows of figures whose mask cuts holes: it reads their pictures and look.
    shadow_cutout: wgpu::RenderPipeline,
    /// [`GLOBALS`] of them, [`GLOBALS_STRIDE`] apart.
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    atlas: Atlas,
    /// The atlas, the lamps, their clusters, the views of the shadows and the cookies.
    shadow_layout: wgpu::BindGroupLayout,
    shadow_group: wgpu::BindGroup,
    shadow_sampler: wgpu::Sampler,
    cookie_sampler: wgpu::Sampler,
    /// The shadows of the last frame or capture, which its passes draw.
    plan: Option<Plan>,
    /// The pictures of the cookies on the graphics card.
    cookies: Vec<Texture>,
    binner: Binner,
    /// Whether a pixel reads only the lamps of its cluster, or all of them, to compare.
    pub(crate) culled: bool,
    /// Whether a view of the shadows draws only what may cast into it, or everything, to compare.
    pub(crate) casters_culled: bool,
    /// The scene's passes of the last frame, as their descriptors said, for the tests.
    #[cfg(test)]
    scene_passes: Vec<ScenePass>,
    /// Whether figures with the same mesh and material share a draw, or each has its own, to
    /// compare.
    pub(crate) instanced: bool,
    /// Whether the graphics card culls the figures that don't blend, against the view and the
    /// depth of what was visible in the last frame, or every figure is drawn, to compare.
    pub(crate) occlusion: Culling,
    culler: Culler,
    /// The things that each view of the shadows draws, one view after the other.
    shadow_instances: wgpu::Buffer,
    cube: Model,
    capsule: Model,
    instances: wgpu::Buffer,
    /// For [`Figure`]s without a skin: [`Point`]s, [`Paint`] and indices, which grow as needed. More
    /// than one only if a frame has more than a buffer may hold.
    figure_pages: Vec<[wgpu::Buffer; 3]>,
    /// Keeps the meshes of figures with a skin, and moves their vertices.
    skinner: Skinner,
    /// What the last frame left out, see [`Renderer::complete`].
    left_out: Option<String>,
    /// The pictures of figures, and plain ones for things.
    textures: Textures,
    /// The samples of each pixel of the picture and of its layers.
    samples: u32,
    /// Color and depth with `samples`, for frames of this size. With 1 sample there is no
    /// color: the scene draws into the frame.
    layers: Option<([u32; 2], u32, Option<wgpu::TextureView>, wgpu::TextureView)>,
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
    meter: Meter,
    stats: Stats,
}

/// Draw calls and their triangles.
#[derive(Clone, Copy, Default)]
struct Count {
    draws: u32,
    triangles: u64,
}

impl std::ops::AddAssign for Count {
    fn add_assign(&mut self, other: Self) {
        self.draws += other.draws;
        self.triangles += other.triangles;
    }
}

/// What a frame draws, on the graphics card.
struct Drawn {
    things: [Part; 2],
    signs: [Part; 2],
    figures: Figures,
    plain: Set,
    /// Each instance, and the sphere around it, to cull them from the views of the shadows.
    instances: Vec<Instance>,
    bounds: Vec<(Vec3, f32)>,
    /// The instances before this may cast shadows: those after are area lights that show.
    casters: usize,
}

/// What a view of the shadows draws: its things, as parts of the instances of the shadows, and
/// its figures, as draws by their index with the instances of the shadows they see.
struct Casting {
    things: [Part; 2],
    figures: Vec<(usize, Range<u32>)>,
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
                ShaderStages::VERTEX_FRAGMENT,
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
        let shadow_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("shadow"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let cookie_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cookie"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let binner = Binner::new(gpu);
        let atlas = Atlas::new(gpu, ShadowBudget::default());
        let (shadow_layout, shadow_group) =
            shadow_group(device, &atlas, &binner, &shadow_sampler, &cookie_sampler);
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
        let brdf_tables = crate::brdf::tables(device);
        let (environment_layout, environment_group) = group(
            device,
            &[
                (
                    ShaderStages::VERTEX_FRAGMENT,
                    cube_array,
                    wgpu::BindingResource::TextureView(&environment_view),
                ),
                (
                    ShaderStages::VERTEX_FRAGMENT,
                    cube_array,
                    wgpu::BindingResource::TextureView(&irradiance_view),
                ),
                (
                    ShaderStages::VERTEX_FRAGMENT,
                    wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    wgpu::BindingResource::Sampler(&smooth),
                ),
                // The BRDF's tables, see `brdf::wgsl`. Only the fragment stage reads them.
                (
                    ShaderStages::FRAGMENT,
                    crate::brdf::TABLES,
                    brdf_tables.as_entire_binding(),
                ),
            ],
        );
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shader.wgsl"),
            source: wgpu::ShaderSource::Wgsl(shader(false).into()),
        });
        let textures = Textures::new(gpu);
        let all = [
            Some(&globals_layout),
            Some(&shadow_layout),
            Some(&textures.layout),
            Some(&environment_layout),
        ];
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("vertex"),
            bind_group_layouts: &all,
            immediate_size: 0,
        });
        // It draws the atlas, so it can't read it.
        let caster = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow"),
            bind_group_layouts: &[Some(&atlas.caster_layout)],
            immediate_size: 0,
        });
        let shadow = pipeline(
            device,
            &shader,
            &caster,
            "shadow",
            (Target::Picture, 1),
            Writes::Shadow { cutout: false },
            Variant::default(),
        );
        // The pictures are in group 2, as for the pictures; group 1, the atlas, isn't read.
        let caster_cutout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shadow cutout"),
            bind_group_layouts: &[Some(&atlas.caster_layout), None, Some(&textures.layout)],
            immediate_size: 0,
        });
        let shadow_cutout = pipeline(
            device,
            &shader,
            &caster_cutout,
            "shadow_cutout",
            (Target::Picture, 1),
            Writes::Shadow { cutout: true },
            Variant::default(),
        );
        let mut renderer = Self {
            format,
            shader,
            area_shader: None,
            layout,
            pipelines: BTreeMap::new(),
            area_pipelines: BTreeMap::new(),
            depth_pipelines: BTreeMap::new(),
            has_areas: false,
            shadow,
            shadow_cutout,
            globals,
            globals_group,
            atlas,
            shadow_layout,
            shadow_group,
            shadow_sampler,
            cookie_sampler,
            plan: None,
            cookies: vec![],
            binner,
            culled: true,
            cube: Model::new(gpu, &cube()),
            capsule: Model::new(gpu, &capsule()),
            instances: instance_buffer(device, 1024),
            casters_culled: true,
            #[cfg(test)]
            scene_passes: vec![],
            instanced: true,
            occlusion: Culling::Off,
            culler: Culler::new(gpu),
            shadow_instances: instance_buffer(device, 1024),
            figure_pages: vec![],
            skinner: Skinner::new(device),
            left_out: None,
            textures,
            samples: SAMPLES,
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
            meter: Meter::default(),
            stats: Stats::default(),
        };
        for target in [Target::Picture, Target::Layers, Target::Capture] {
            renderer.make_pipeline(&gpu.device, target, Variant::default());
        }
        renderer.set_environment(gpu, None);
        renderer
    }

    /// The pipeline of `variant` into `target`, made unless it was, also with area lights once
    /// their shader is made.
    fn make_pipeline(&mut self, device: &wgpu::Device, target: Target, variant: Variant) {
        let formats: &[TextureFormat] = match target {
            Target::Picture => &[self.format],
            Target::Layers => &[HDR, HDR, HDR],
            Target::Capture => &[crate::ibl::FORMAT],
        };
        let key = (target, variant);
        let shaders = [
            (&mut self.pipelines, Some(&self.shader)),
            (&mut self.area_pipelines, self.area_shader.as_ref()),
        ];
        for (pipelines, shader) in shaders {
            if let Some(shader) = shader
                && !pipelines.contains_key(&key)
            {
                let made = pipeline(
                    device,
                    shader,
                    &self.layout,
                    "vertex",
                    (target, self.samples),
                    Writes::Colors(formats),
                    variant,
                );
                pipelines.insert(key, made);
            }
        }
    }

    /// The pipeline of the first pass of culling for `key`, made unless it was. Things are
    /// drawn with the default.
    fn make_depth_pipeline(&mut self, device: &wgpu::Device, key: (Variant, bool)) {
        if !self.depth_pipelines.contains_key(&key) {
            let (variant, cutout) = key;
            let writes = Writes::Depth { cutout };
            let made = pipeline(
                device,
                &self.shader,
                &self.layout,
                "vertex",
                (Target::Picture, self.samples),
                writes,
                variant,
            );
            self.depth_pipelines.insert(key, made);
        }
    }

    /// For the lamps of the last frame or capture: with the code of area lights only if one of
    /// them is an area light.
    fn pipeline(&self, target: Target, variant: Variant) -> &wgpu::RenderPipeline {
        let pipelines = if self.has_areas {
            &self.area_pipelines
        } else {
            &self.pipelines
        };
        &pipelines[&(target, variant)]
    }

    /// Lights each frame from now on with `lights`, besides the sun: every parallel light, and
    /// lamps up to [`LIGHTS`](crate::LIGHTS) in all, those nearest to the eye. A pixel reads only
    /// the lamps that reach its cluster, see [`cluster`](crate::cluster). They are the same for
    /// each view.
    pub fn set_lights(&mut self, lights: &[Light]) {
        self.lights = lights.to_vec();
    }

    /// What each frame from now on may spend on shadows. See [`shadow`](crate::shadow).
    pub fn set_shadow_budget(&mut self, gpu: &Gpu, budget: ShadowBudget) {
        if self.atlas.set_budget(gpu, budget) {
            let (layout, group) = shadow_group(
                &gpu.device,
                &self.atlas,
                &self.binner,
                &self.shadow_sampler,
                &self.cookie_sampler,
            );
            (self.shadow_layout, self.shadow_group) = (layout, group);
        }
    }

    /// What each frame may spend on shadows.
    #[must_use]
    pub fn shadow_budget(&self) -> ShadowBudget {
        self.atlas.budget
    }

    /// The pictures that spots shine through, at most [`COOKIES`](crate::shadow::COOKIES): a
    /// [`Light::cookie`] picks one by its index. Each is scaled to
    /// [`COOKIE_SIZE`](crate::shadow::COOKIE_SIZE) on a side, and stretched over the square
    /// around the spot's cone, its top toward the spot's up. sRGB, as in a picture editor.
    /// Sends them only when they change.
    pub fn set_cookies(&mut self, gpu: &Gpu, pictures: &[Texture]) {
        let pictures = &pictures[..pictures.len().min(crate::shadow::COOKIES)];
        if self.cookies != pictures {
            self.atlas.set_cookies(gpu, pictures);
            self.cookies = pictures.to_vec();
        }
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
        let drawn = self.prepare(gpu, view.eye, things, &[], figures);
        let (grid, _) = self.write_lamps(gpu, view, 1.0, false);
        let sun = self.plan.as_ref().map_or(crate::shadow::NONE, |p| p.sun);
        let globals = globals(view, [1, 1], grid, sun, &[]);
        self.write_globals(gpu, 0, &globals);
        self.write_faces(gpu, 1, &globals, at);
        self.capture_depth(gpu, cube.size());
        let casting = self.write_casters(gpu, &drawn);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let mut meter = Meter::default();
        self.shadows(&mut encoder, &drawn, &casting, &mut meter);
        self.record_capture(&mut encoder, &drawn, cube, index, 1, &mut meter);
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

    /// Switches to `preset` from the next frame on, with no restart: its post stages from
    /// `stages`, its samples and its shadows. The targets of the stages it turns off are freed.
    /// The game applies its render scale, texture cap and frame rate. Gives the samples chosen, as
    /// [`Renderer::set_samples`].
    ///
    /// # Errors
    /// If its stages are wrong. Then nothing changes.
    pub fn set_preset(
        &mut self,
        gpu: &Gpu,
        preset: &crate::post::Preset,
        stages: &crate::post::Stages,
    ) -> Result<u32, Error> {
        let passes = preset.passes(stages)?;
        let post = if passes.passes.is_empty() {
            None
        } else {
            Some(Scene::new(gpu, &passes, self.format)?)
        };
        if post.is_some() {
            // The scene draws into the layers of the post effects now, and `set_samples` keeps
            // these when the samples stay the same.
            self.layers = None;
        }
        self.post = post;
        self.set_shadow_budget(gpu, preset.shadows);
        Ok(self.set_samples(gpu, preset.samples))
    }

    /// Whether it draws with post effects.
    #[must_use]
    pub fn has_post(&self) -> bool {
        self.post.is_some()
    }

    /// Whether each frame from now on asks the graphics card how long its passes took and how
    /// full the clusters are. The answers come a few frames late, in [`Renderer::stats`]. A card
    /// without timestamps still answers for the clusters.
    pub fn set_measured(&mut self, gpu: &Gpu, on: bool) {
        self.meter = if on {
            Meter::new(gpu)
        } else {
            Meter::default()
        };
    }

    /// Whether the graphics card culls the hidden figures from the next frame on. The default is
    /// [`Culling::Off`]. Culling never changes a pixel, only the time.
    pub fn set_culling(&mut self, culling: Culling) {
        self.occlusion = culling;
    }

    /// Draws each pixel with `samples` from the next frame on, with post effects or without: 1
    /// for no smoothing of the edges, or 2, 4 or 8 for some. The default is 4. Gives what it
    /// chose: the most that the card can, up to `samples`. Every card can do 1 and 4.
    pub fn set_samples(&mut self, gpu: &Gpu, samples: u32) -> u32 {
        let formats = [self.format, HDR, DEPTH];
        let chosen = SAMPLE_COUNTS
            .into_iter()
            .find(|&n| n <= samples.max(1) && gpu.can_sample(&formats, n))
            .expect("every card can do 1");
        if chosen != self.samples {
            self.samples = chosen;
            self.layers = None;
            self.depth_pipelines.clear();
            self.area_pipelines.clear();
            let keys: Vec<(Target, Variant)> = self.pipelines.keys().copied().collect();
            self.pipelines.clear();
            for (target, variant) in keys {
                self.make_pipeline(&gpu.device, target, variant);
            }
        }
        chosen
    }

    /// The samples of each pixel, see [`Renderer::set_samples`].
    #[must_use]
    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// What the last frame cost. The counts are those of the last frame, the times and the
    /// clusters those of the last frame that the card answered for.
    #[must_use]
    pub fn stats(&self) -> &Stats {
        &self.stats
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

    /// Whether the last frame drew all it was given.
    ///
    /// # Errors
    /// If the frame has more than the buffers of the graphics card may hold, with the limit it
    /// met. The frame then drew the rest.
    pub fn complete(&self) -> Result<(), Error> {
        match &self.left_out {
            Some(why) => Err(Error::new(format!("the frame isn't complete: {why}"))),
            None => Ok(()),
        }
    }

    /// Skinned meshes on the card, those sent so far, and buffers of moved vertices.
    #[cfg(test)]
    pub(crate) fn skinned_meshes(&self) -> (usize, usize, usize) {
        self.skinner.counts()
    }

    /// Sends the meshes of `figures` to the card and moves those with a skin, which are in `all`
    /// by their index in the frame. Each draw then knows its buffers.
    fn place(&mut self, gpu: &Gpu, figures: &mut Figures, all: &[Figure]) {
        let (pages, said) = pages(&mut figures.draws, gpu.most_bytes());
        if let Err(why) = said {
            self.left_out = Some(why);
        }
        const USES: [BufferUsages; 3] = [
            BufferUsages::VERTEX,
            BufferUsages::VERTEX,
            BufferUsages::INDEX,
        ];
        for (i, page) in pages.into_iter().enumerate() {
            if self.figure_pages.len() == i {
                let new = USES.map(|usage| buffer(&gpu.device, 1 << 12, usage));
                self.figure_pages.push(new);
            }
            let to = &mut self.figure_pages[i];
            let bytes: [&[u8]; 3] = [
                bytemuck::cast_slice(&figures.points[page.points.clone()]),
                bytemuck::cast_slice(&figures.paint[page.points]),
                bytemuck::cast_slice(&figures.indices[page.indices]),
            ];
            for ((to, bytes), usage) in to.iter_mut().zip(bytes).zip(USES) {
                write(gpu, to, bytes, usage);
            }
            let [points, paint, indices] = to.clone();
            figures.sources.push(Source {
                points: (points, 0),
                paint,
                indices,
            });
        }
        let skinned: Vec<(usize, &Figure)> = (figures.draws.iter().enumerate())
            .filter_map(|(d, draw)| Some((d, all.get(draw.skin?)?)))
            .collect();
        let moved: Vec<&Figure> = skinned.iter().map(|&(_, f)| f).collect();
        for ((d, _), source) in skinned.iter().zip(self.skinner.run(gpu, &moved)) {
            let draw = &mut figures.draws[*d];
            match source {
                Ok(Some(source)) => {
                    draw.source = figures.sources.len();
                    figures.sources.push(source);
                }
                Ok(None) => draw.indices = 0..0,
                Err(why) => {
                    draw.indices = 0..0;
                    self.left_out = Some(why);
                }
            }
        }
    }

    /// As many of each of `things`, `signs` and `figures` as fit the buffer of the instances and
    /// that of the looks, beside `shown` area lights.
    fn fitting<'a>(
        &mut self,
        gpu: &Gpu,
        (things, signs, figures): (&'a [Thing], &'a [Thing], &'a [Figure]),
        shown: usize,
    ) -> (&'a [Thing], &'a [Thing], &'a [Figure]) {
        let most = |bytes: u64, each: u64| usize::try_from(bytes / each).unwrap_or(usize::MAX);
        // The culling reads the instances in a shader.
        let instances = most(gpu.most_bound(), size_of::<Instance>() as u64);
        // The first look is that of things.
        let looks = most(gpu.most_bytes(), crate::texture::LOOK_STRIDE).saturating_sub(1 + shown);
        let given = (things.len(), signs.len(), figures.len());
        let mut room = instances.saturating_sub(shown);
        let things = &things[..things.len().min(room)];
        room -= things.len();
        let signs = &signs[..signs.len().min(room)];
        room -= signs.len();
        let figures = &figures[..figures.len().min(room).min(looks)];
        if (things.len(), signs.len(), figures.len()) != given {
            self.left_out = Some(format!(
                "this graphics card allows {instances} things and {looks} figures in a frame"
            ));
        }
        (things, signs, figures)
    }

    /// Sends what a frame draws to the graphics card.
    /// `eye` sorts the figures that blend.
    fn prepare(
        &mut self,
        gpu: &Gpu,
        eye: Vec3,
        things: &[Thing],
        signs: &[Thing],
        figures: &[Figure],
    ) -> Drawn {
        // The area lights that show, after the figures: they cast no shadow.
        let shown: Vec<Figure> = self
            .lights
            .iter()
            .filter_map(crate::area::surfaces)
            .flatten()
            .collect();
        self.left_out = None;
        let (things, signs, figures) = self.fitting(gpu, (things, signs, figures), shown.len());
        let count = things.len() + signs.len() + figures.len() + shown.len();
        let mut instances = Vec::with_capacity(count);
        let mut bounds = Vec::with_capacity(count);
        let things = parts(&mut instances, &mut bounds, things, false);
        let signs = parts(&mut instances, &mut bounds, signs, true);
        let casters = instances.len() + figures.len();
        self.textures.forget_unused();
        self.textures.write_looks(gpu, figures.iter().chain(&shown));
        let textures = &mut self.textures;
        let plain = textures.prepare(gpu, [None; 5], [&crate::Sampling::default(); 5]);
        let instanced = self.instanced;
        let skinner = &mut self.skinner;
        skinner.start();
        let all = figures;
        let mut figures = Figures::new(
            |f| skinner.sphere(gpu, f),
            all,
            &shown,
            &mut instances,
            &mut bounds,
            eye,
            instanced,
            |f| {
                let s = &f.sampling;
                textures.prepare(
                    gpu,
                    [
                        &f.base_color,
                        &f.normal,
                        &f.surface,
                        &f.occlusion,
                        &f.emissive_map,
                    ]
                    .map(Option::as_ref),
                    [
                        &s.base_color,
                        &s.normal,
                        &s.surface,
                        &s.occlusion,
                        &s.emissive,
                    ],
                )
            },
        );
        let variants: Vec<Variant> = figures.draws.iter().map(|d| d.variant).collect();
        for variant in variants {
            for target in [Target::Picture, Target::Layers, Target::Capture] {
                self.make_pipeline(&gpu.device, target, variant);
            }
        }
        let bytes: &[u8] = bytemuck::cast_slice(&instances);
        if bytes.len() as u64 > self.instances.size() {
            let most = gpu.most_bound() / size_of::<Instance>() as u64;
            let count = (instances.len().next_power_of_two() as u64).min(most);
            let count = usize::try_from(count).expect("no more than twice the instances");
            self.instances = instance_buffer(&gpu.device, count);
        }
        gpu.queue.write_buffer(&self.instances, 0, bytes);
        self.place(gpu, &mut figures, all);
        Drawn {
            things,
            signs,
            figures,
            plain,
            instances,
            bounds,
            casters,
        }
    }

    /// For each view of the shadows, what may cast into it, and sends those things as the
    /// instances of the shadows. Without `casters_culled`, every view draws everything.
    fn write_casters(&mut self, gpu: &Gpu, drawn: &Drawn) -> Vec<Casting> {
        let Some(plan) = &self.plan else {
            return vec![];
        };
        let mut list: Vec<Instance> = vec![];
        let count = |n: usize| u32::try_from(n).expect("fewer things than memory holds");
        let mut casting: Vec<Casting> = (0..plan.drawn.len())
            .map(|slot| {
                let sees = |i: usize| {
                    let (middle, radius) = drawn.bounds[i];
                    !self.casters_culled || plan.sees(slot, middle, radius)
                };
                let things = drawn.things.clone().map(|(boxes, range)| {
                    let start = list.len();
                    let range = range.start as usize..range.end as usize;
                    let seen = drawn.instances[range.clone()]
                        .iter()
                        .zip(range)
                        .filter(|&(_, i)| sees(i));
                    list.extend(seen.map(|(&instance, _)| instance));
                    (boxes, count(start)..count(list.len()))
                });
                let figures = (0..)
                    .zip(&drawn.figures.draws)
                    .map(|(f, draw)| {
                        let start = list.len();
                        let range = draw.instances.start as usize..draw.instances.end as usize;
                        // The area lights that show come after the casters, in draws of their own.
                        let seen = range
                            .filter(|&i| i < drawn.casters && sees(i))
                            .map(|i| drawn.instances[i]);
                        list.extend(seen);
                        (f, count(start)..count(list.len()))
                    })
                    .filter(|(_, seen)| !seen.is_empty())
                    .collect();
                Casting { things, figures }
            })
            .collect();
        // Each view has its own copy of what it sees, so these may be more than a frame's.
        let bytes = size_of_val(&list[..]) as u64;
        if let Err(why) = over("what casts shadows", bytes, gpu.most_bytes()) {
            self.left_out = Some(why);
            list.clear();
            for view in &mut casting {
                view.figures.clear();
                view.things = [(true, 0..0), (false, 0..0)];
            }
        }
        write(
            gpu,
            &mut self.shadow_instances,
            bytemuck::cast_slice(&list),
            BufferUsages::VERTEX,
        );
        casting
    }

    /// Sends the lamps of a frame seen by `view` and their shadows, and gives their grid and the
    /// lights in sight: every parallel one, and each lamp whose reach the view sees.
    fn write_lamps(&mut self, gpu: &Gpu, view: &View, aspect: f32, culled: bool) -> (Grid, u32) {
        let (given, first) = crate::light::chosen(&self.lights, view.eye);
        let near = given[first..].iter().map(|&i| &self.lights[i]);
        let in_sight = first + near.filter(|l| seen(view, aspect, l.at, l.reach)).count();
        let plan = Plan::of(view, aspect, &self.lights, &given, first, self.atlas.budget);
        let mut lamps = lamps(&self.lights, view.eye).0;
        plan.apply(&mut lamps);
        self.has_areas = lamps.iter().any(|l| l.shape != crate::area::POINT);
        if self.has_areas && self.area_shader.is_none() {
            let shader = gpu
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("shader.wgsl with area lights"),
                    source: wgpu::ShaderSource::Wgsl(shader(true).into()),
                });
            self.area_shader = Some(shader);
            let keys: Vec<(Target, Variant)> = self.pipelines.keys().copied().collect();
            for (target, variant) in keys {
                self.make_pipeline(&gpu.device, target, variant);
            }
        }
        self.binner.write(gpu, &lamps);
        self.atlas.write(gpu, &plan);
        self.plan = Some(plan);
        let grid = Grid::new(view, aspect, first, lamps.len(), culled);
        (grid, u32::try_from(in_sight).expect("at most LIGHTS"))
    }

    fn write_globals(&self, gpu: &Gpu, slot: usize, globals: &Globals) {
        gpu.queue.write_buffer(
            &self.globals,
            slot as u64 * GLOBALS_STRIDE,
            bytemuck::bytes_of(globals),
        );
    }

    /// The globals of the six faces of a cube seen from `at`, from `slot` on. They see the
    /// environment alone, as the probes may be what they capture, and every lamp, as the
    /// clusters are those of the frame.
    fn write_faces(&self, gpu: &Gpu, slot: usize, frame: &Globals, at: Vec3) {
        for face in 0..6 {
            let globals = Globals {
                picture_from_world: face_matrix(at, face),
                eye: [at.x, at.y, at.z],
                probe_count: 0,
                grid: Grid {
                    culled: 0,
                    ..frame.grid
                },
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

    /// Draws each view of the plan into its tile of the atlas, with what `casting` says it sees:
    /// a pass for each page it uses.
    fn shadows(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        drawn: &Drawn,
        casting: &[Casting],
        meter: &mut Meter,
    ) -> Count {
        let mut count = Count::default();
        let Some(plan) = &self.plan else {
            return count;
        };
        for (page, layer) in (0..).zip(&self.atlas.layers) {
            let tiles: Vec<(usize, crate::shadow::Tile)> = (0..)
                .zip(&plan.drawn)
                .filter(|(_, (_, t))| t.page == page)
                .map(|(slot, &(_, t))| (slot, t))
                .collect();
            if tiles.is_empty() {
                continue;
            }
            let timed = meter.pass("shadows");
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("shadow"),
                depth_stencil_attachment: Some(cleared(layer, wgpu::StoreOp::Store)),
                timestamp_writes: meter.render(timed),
                ..Default::default()
            });
            for (slot, t) in tiles {
                // The figures of the last tile may have left the pipeline of cutouts.
                pass.set_pipeline(&self.shadow);
                #[allow(clippy::cast_precision_loss)] // Within the atlas.
                pass.set_viewport(
                    t.x as f32,
                    t.y as f32,
                    t.size as f32,
                    t.size as f32,
                    0.0,
                    1.0,
                );
                pass.set_scissor_rect(t.x, t.y, t.size, t.size);
                let offset = u32::try_from(slot as u64 * CASTER_STRIDE).expect("at most 64 KiB");
                pass.set_bind_group(0, &self.atlas.caster_group, &[offset]);
                let c = &casting[slot];
                count += self.draw_parts(&mut pass, &c.things, &self.shadow_instances);
                let figures = &drawn.figures;
                count +=
                    self.some_figures(&mut pass, figures, None, &c.figures, &self.shadow_instances);
            }
        }
        count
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
        meter: &mut Meter,
    ) -> Count {
        let mut count = Count::default();
        self.filter.sky(encoder, cube, index);
        let (_, depth) = self.capture_depth.as_ref().expect("made before");
        for face in 0..6 {
            let view = cube.face(index, face, 0);
            let timed = meter.pass("probes");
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
                timestamp_writes: meter.render(timed),
                ..Default::default()
            });
            pass.set_pipeline(self.pipeline(Target::Capture, Variant::default()));
            let offset = u32::try_from((slot + face as usize) as u64 * GLOBALS_STRIDE)
                .expect("a few kilobytes");
            pass.set_bind_group(0, &self.globals_group, &[offset]);
            pass.set_bind_group(1, &self.shadow_group, &[]);
            pass.set_bind_group(3, &self.environment_group, &[]);
            count += self.models(&mut pass, &drawn.things, Some(&drawn.plain));
            count += self.figures(&mut pass, &drawn.figures, Some(Target::Capture));
        }
        count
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
        let mut meter = std::mem::take(&mut self.meter);
        meter.read(gpu);
        let drawn = self.prepare(gpu, view.eye, things, signs, figures);
        #[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
        let aspect = frame.size[0] as f32 / frame.size[1] as f32;
        let (mut grid, lights) = self.write_lamps(gpu, view, aspect, self.culled);
        if self.post.as_ref().is_some_and(|post| post.chain.jitters()) {
            grid = grid.jittered(frame.size);
        }
        let sun = self.plan.as_ref().map_or(crate::shadow::NONE, |p| p.sun);
        let mut globals = globals(view, frame.size, grid, sun, &self.probes);
        let camera = Camera::of(view, aspect);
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

        let samples = self.samples;
        if self.post.is_none()
            && (self.layers.as_ref()).is_none_or(|l| (l.0, l.1) != (frame.size, samples))
        {
            let layer = |format, usage| {
                let usage = TextureUsages::RENDER_ATTACHMENT | usage;
                layer(&gpu.device, frame.size, format, samples, usage)
            };
            // The culling reads the depth.
            let depth = layer(DEPTH, TextureUsages::TEXTURE_BINDING);
            let color = (samples > 1).then(|| layer(self.format, TextureUsages::empty()));
            self.layers = Some((frame.size, samples, color, depth));
        }
        let casting = self.write_casters(gpu, &drawn);
        #[cfg(test)]
        self.scene_passes.clear();
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        if self.culled {
            let timed = meter.pass("clusters");
            self.binner
                .bin(gpu, &mut encoder, &grid, meter.compute(timed));
        }
        let mut count = self.shadows(&mut encoder, &drawn, &casting, &mut meter);
        for &i in &stale {
            let cube = u32::try_from(i + 1).expect("a few");
            count += self.record_capture(
                &mut encoder,
                &drawn,
                &self.scratch,
                0,
                1 + 6 * i,
                &mut meter,
            );
            self.filter.downsample(gpu, &mut encoder, &self.scratch);
            self.filter
                .specular(gpu, &mut encoder, &self.scratch, &self.environment, cube);
            self.filter
                .irradiance(gpu, &mut encoder, &self.scratch, &self.irradiance, cube);
        }
        self.stale.fill(false);
        // The figures that the graphics card may cull: all but blends, which come after them.
        let mut culled: Vec<usize> = (0..drawn.figures.draws.len())
            .filter(|&f| {
                let draw = &drawn.figures.draws[f];
                self.occlusion != Culling::Off && !draw.variant.blend && !draw.indices.is_empty()
            })
            .collect();
        let batches: Vec<Batch> = culled
            .iter()
            .map(|&f| {
                let draw = &drawn.figures.draws[f];
                Batch {
                    indices: draw.indices.clone(),
                    base: draw.base,
                    instances: draw.instances.clone(),
                }
            })
            .collect();
        {
            let [r, g, b] = SKY.map(f64::from);
            let sky = wgpu::Color { r, g, b, a: 1.0 };
            let clear = wgpu::Color::TRANSPARENT;
            let (layers, depth, store, picture) = match &mut self.post {
                Some(post) => {
                    let resolved = post.resolved();
                    let layers = post.layers(gpu, frame.size, samples, DEPTH);
                    let colors = [sky, clear, clear];
                    let colors = match &layers.colors {
                        Some(views) => (views.clone().map(Some).into_iter())
                            .zip(resolved)
                            .zip(colors)
                            .map(|((view, resolve), clear)| (view, resolve, clear))
                            .collect(),
                        None => (resolved.into_iter().zip(colors))
                            .map(|(view, clear)| (None, view, clear))
                            .collect(),
                    };
                    // The post passes read it.
                    let depth = layers.depth.clone();
                    (colors, depth, wgpu::StoreOp::Store, Target::Layers)
                }
                None => {
                    let (_, _, color, depth) = self.layers.as_ref().expect("made above");
                    let colors = vec![(color.clone(), frame.view.clone(), sky)];
                    (
                        colors,
                        depth.clone(),
                        wgpu::StoreOp::Discard,
                        Target::Picture,
                    )
                }
            };
            // Culling adds a first pass to the scene, for the depth alone: it runs only where it
            // may hide more than that costs.
            let cost = split_cost(bytes(depth.texture()));
            let wanted = match self.occlusion {
                Culling::Off => false,
                Culling::Auto => {
                    !culled.is_empty() && (self.culler).wanted(gpu, &batches, cost, &meter.times)
                }
                Culling::Always => {
                    self.culler.hear(gpu, &meter.times);
                    true
                }
            };
            (self.culler).chose(wanted && !culled.is_empty(), &batches, cost);
            if !wanted {
                culled.clear();
            }
            let occlusion = !culled.is_empty();
            if occlusion {
                self.make_depth_pipeline(&gpu.device, (Variant::default(), false));
                for &f in &culled {
                    let draw = &drawn.figures.draws[f];
                    self.make_depth_pipeline(&gpu.device, (draw.variant, draw.cutout));
                }
                let matrix = globals.picture_from_world;
                let size = size_of::<Instance>();
                let pixels = frame.size;
                (self.culler).prepare(gpu, matrix, &camera, pixels, &batches, &drawn.bounds, size);
                let timed = meter.pass(EARLY);
                let timed = meter.compute(timed);
                (self.culler).early(gpu, &mut encoder, &self.instances, timed);
            }
            // With culling, the scene is drawn in two passes. The first draws what was visible in
            // the last frame, for its depth only: it writes no colour and shades nothing, but
            // where a mask cuts holes. The second starts again and draws all that
            // shows, in the order of the frame: of two at the same depth the first wins, as
            // without culling, whatever the last frame saw.
            // `layers` holds the view with samples, if there are several, then where it resolves
            // to. With 1 sample, the scene draws there itself.
            let colors: Vec<_> = layers
                .iter()
                .map(|(samples, resolved, clear)| {
                    let (view, resolve_target, store) = match samples {
                        Some(view) => (view, Some(resolved), wgpu::StoreOp::Discard),
                        None => (resolved, None, wgpu::StoreOp::Store),
                    };
                    Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(*clear),
                            store,
                        },
                    })
                })
                .collect();
            let depths = |store| wgpu::RenderPassDepthStencilAttachment {
                view: &depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store,
                }),
                stencil_ops: None,
            };
            // Owned, as the culling between the passes changes the renderer.
            let plain = self.pipeline(picture, Variant::default()).clone();
            let groups = [
                &self.globals_group,
                &self.shadow_group,
                &self.environment_group,
            ]
            .map(Clone::clone);
            let start = |pass: &mut wgpu::RenderPass<'_>, pipeline: &wgpu::RenderPipeline| {
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &groups[0], &[0]);
                pass.set_bind_group(1, &groups[1], &[]);
                pass.set_bind_group(3, &groups[2], &[]);
            };
            if occlusion {
                let timed = meter.pass(SCENE_EARLY);
                let descriptor = wgpu::RenderPassDescriptor {
                    label: Some("picture, early"),
                    depth_stencil_attachment: Some(depths(wgpu::StoreOp::Store)),
                    timestamp_writes: meter.render(timed),
                    ..Default::default()
                };
                #[cfg(test)]
                self.scene_passes.push(ScenePass::of(&descriptor));
                let mut pass = encoder.begin_render_pass(&descriptor);
                let depth_only = &self.depth_pipelines[&(Variant::default(), false)];
                start(&mut pass, depth_only);
                count += self.models(&mut pass, &drawn.things, Some(&drawn.plain));
                count += self.culled_figures(&mut pass, &drawn.figures, picture, &culled, false);
                drop(pass);
                let size = frame.size;
                let timed = meter.pass(PYRAMID);
                let timed = meter.compute(timed);
                (self.culler).pyramid(gpu, &mut encoder, &depth, size, &camera, timed);
                let timed = meter.pass(LATE);
                let timed = meter.compute(timed);
                (self.culler).late(gpu, &mut encoder, &self.instances, timed);
            }
            let timed = meter.pass("scene");
            let descriptor = wgpu::RenderPassDescriptor {
                label: Some("picture"),
                color_attachments: &colors,
                depth_stencil_attachment: Some(depths(store)),
                timestamp_writes: meter.render(timed),
                ..Default::default()
            };
            #[cfg(test)]
            self.scene_passes.push(ScenePass::of(&descriptor));
            let mut pass = encoder.begin_render_pass(&descriptor);
            start(&mut pass, &plain);
            count += self.models(&mut pass, &drawn.things, Some(&drawn.plain));
            if occlusion {
                count += self.culled_figures(&mut pass, &drawn.figures, picture, &culled, true);
                let blends: Vec<(usize, Range<u32>)> = (0..)
                    .zip(&drawn.figures.draws)
                    .filter(|(_, draw)| draw.variant.blend)
                    .map(|(f, draw)| (f, draw.instances.clone()))
                    .collect();
                let figures = &drawn.figures;
                count +=
                    self.some_figures(&mut pass, figures, Some(picture), &blends, &self.instances);
            } else {
                count += self.figures(&mut pass, &drawn.figures, Some(picture));
            }
            pass.set_pipeline(&plain);
            count += self.models(&mut pass, &drawn.signs, Some(&drawn.plain));
        }
        if let Some(post) = &mut self.post {
            post.finish(gpu, &mut encoder, &camera, frame, &mut meter);
        }
        meter.finish(&mut encoder, self.culled.then_some(&self.binner.clusters));
        gpu.queue.submit([encoder.finish()]);
        meter.submitted();
        self.culler.submitted();
        let shadow_views = self.plan.as_ref().map_or(0, |p| p.drawn.len());
        self.stats = Stats {
            draw_calls: count.draws,
            triangles: count.triangles,
            lights,
            shadow_views: u32::try_from(shadow_views).expect("at most MOST_VIEWS"),
            fullest_cluster: if self.culled { meter.fullest } else { None },
            target_bytes: self.target_bytes(),
            times: meter.times.clone(),
            culling: self.culler.culled(),
        };
        self.meter = meter;
    }

    /// Bytes of what it draws into.
    fn target_bytes(&self) -> u64 {
        let own = match &self.post {
            Some(post) => post.bytes(),
            None => self.layers.as_ref().map_or(0, |(_, _, color, depth)| {
                color.as_ref().map_or(0, |c| bytes(c.texture())) + bytes(depth.texture())
            }),
        };
        let cubes = self.environment.bytes() + self.irradiance.bytes() + self.scratch.bytes();
        let capture = self
            .capture_depth
            .as_ref()
            .map_or(0, |(_, depth)| bytes(depth.texture()));
        own + self.atlas.bytes() + cubes + capture + self.culler.bytes()
    }

    /// With `pictures` for a pipeline that reads them.
    fn models(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        parts: &[Part],
        pictures: Option<&Set>,
    ) -> Count {
        if let Some(pictures) = pictures {
            let offset = Textures::offset(None);
            pass.set_bind_group(2, self.textures.group(pictures), &[offset]);
        }
        self.draw_parts(pass, parts, &self.instances)
    }

    /// `parts` of `instances`, each with its mesh.
    fn draw_parts(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        parts: &[Part],
        instances: &wgpu::Buffer,
    ) -> Count {
        let mut count = Count::default();
        pass.set_vertex_buffer(1, instances.slice(..));
        // A browser warns about a draw of nothing.
        for (boxes, instances) in parts.iter().filter(|(_, some)| !some.is_empty()) {
            let model = if *boxes { &self.cube } else { &self.capsule };
            pass.set_vertex_buffer(0, model.points.slice(..));
            pass.set_vertex_buffer(2, model.paint.slice(..));
            pass.set_index_buffer(model.indices.slice(..), wgpu::IndexFormat::Uint16);
            pass.draw_indexed(0..model.count, 0, instances.clone());
            count.draws += 1;
            count.triangles += u64::from(model.count / 3) * instances.len() as u64;
        }
        count
    }

    /// Into `target` with the pipeline of each, or into the shadow atlas with `None`. Lines and
    /// points cast no shadows, and a mask cuts holes in the shadow as in the picture.
    fn figures(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        figures: &Figures,
        target: Option<Target>,
    ) -> Count {
        let all: Vec<(usize, Range<u32>)> = (0..)
            .zip(&figures.draws)
            .map(|(f, draw)| (f, draw.instances.clone()))
            .collect();
        self.some_figures(pass, figures, target, &all, &self.instances)
    }

    /// As [`Renderer::figures`], only the draws of `figures` whose index is in `some`, each with
    /// its range of `instances`.
    fn some_figures(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        figures: &Figures,
        target: Option<Target>,
        some: &[(usize, Range<u32>)],
        instances: &wgpu::Buffer,
    ) -> Count {
        let mut count = Count::default();
        if some.is_empty() {
            return count;
        }
        pass.set_vertex_buffer(1, instances.slice(..));
        let mut source = None;
        let mut current = None;
        let mut cutting = None;
        for (draw, instances) in some.iter().map(|(f, i)| (&figures.draws[*f], i)) {
            // A browser warns about a draw of nothing.
            if draw.indices.is_empty() {
                continue;
            }
            match target {
                Some(target) => {
                    if current != Some(draw.variant) {
                        pass.set_pipeline(self.pipeline(target, draw.variant));
                        current = Some(draw.variant);
                    }
                    pass.set_bind_group(2, self.textures.group(&draw.set), &[draw.look]);
                }
                None if draw.variant.topology != Topology::Triangles => continue,
                None => {
                    if cutting != Some(draw.cutout) {
                        let cut = draw.cutout;
                        pass.set_pipeline(if cut {
                            &self.shadow_cutout
                        } else {
                            &self.shadow
                        });
                        cutting = Some(cut);
                    }
                    if draw.cutout {
                        pass.set_bind_group(2, self.textures.group(&draw.set), &[draw.look]);
                    }
                }
            }
            if source != Some(draw.source) {
                figures.sources[draw.source].bind(pass);
                source = Some(draw.source);
            }
            pass.draw_indexed(draw.indices.clone(), draw.base, instances.clone());
            count.draws += 1;
            if draw.variant.topology == Topology::Triangles {
                count.triangles +=
                    u64::from(draw.indices.len() as u32 / 3) * instances.len() as u64;
            }
        }
        count
    }
    /// The draws of `figures` whose index is in `culled`, with the instances that the culling of
    /// the early or the late pass kept, the early ones for their depth alone. The triangles count all instances: the card alone knows
    /// how many it drew.
    fn culled_figures(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        figures: &Figures,
        target: Target,
        culled: &[usize],
        late: bool,
    ) -> Count {
        let mut count = Count::default();
        let out = self.culler.out();
        let multi = self.culler.multi();
        let mut source = None;
        if multi {
            pass.set_vertex_buffer(1, out.slice(..));
        }
        let mut current = None;
        let mut i = 0;
        while i < culled.len() {
            let draw = &figures.draws[culled[i]];
            // The early pass is for the depth alone.
            let key = (draw.variant, !late && draw.cutout);
            if current != Some(key) {
                pass.set_pipeline(if late {
                    self.pipeline(target, draw.variant)
                } else {
                    &self.depth_pipelines[&key]
                });
                current = Some(key);
            }
            pass.set_bind_group(2, self.textures.group(&draw.set), &[draw.look]);
            if source != Some(draw.source) {
                figures.sources[draw.source].bind(pass);
                source = Some(draw.source);
            }
            let mut end = i + 1;
            if multi {
                // Batches with the same pipeline, pictures and buffers go out as one.
                while culled.get(end).is_some_and(|&f| {
                    let next = &figures.draws[f];
                    (next.variant, next.set, next.look, next.source)
                        == (draw.variant, draw.set, draw.look, draw.source)
                }) {
                    end += 1;
                }
            } else {
                let at = u64::from(draw.instances.start) * size_of::<Instance>() as u64;
                pass.set_vertex_buffer(1, out.slice(at..));
            }
            self.culler.draw(pass, i..end, late);
            count.draws += 1;
            if !late {
                for &f in &culled[i..end] {
                    let draw = &figures.draws[f];
                    if draw.variant.topology == Topology::Triangles {
                        count.triangles +=
                            u64::from(draw.indices.len() as u32 / 3) * draw.instances.len() as u64;
                    }
                }
            }
            i = end;
        }
        count
    }
}

/// Writes `bytes` to the start of `buffer`, which first grows if they don't fit. Never more than
/// [`Gpu::most_bytes`]: see [`over`].
pub(crate) fn write(gpu: &Gpu, buffer: &mut wgpu::Buffer, bytes: &[u8], usage: BufferUsages) {
    if bytes.len() as u64 > buffer.size() {
        let most = usize::try_from(gpu.most_bytes()).unwrap_or(usize::MAX);
        let size = bytes.len().next_power_of_two().min(most);
        *buffer = self::buffer(&gpu.device, size, usage);
    }
    if !bytes.is_empty() {
        gpu.queue.write_buffer(buffer, 0, bytes);
    }
}

pub(crate) fn buffer(device: &wgpu::Device, size: usize, usage: BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("figures"),
        size: size as u64,
        usage: usage | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// Whether these are boxes, not round things, and which instances they are.
type Part = (bool, Range<u32>);

/// Adds `all` to the instances, those with the same mesh next to each other, and the sphere around
/// each to `bounds`.
fn parts(
    instances: &mut Vec<Instance>,
    bounds: &mut Vec<(Vec3, f32)>,
    all: &[Thing],
    is_sign: bool,
) -> [Part; 2] {
    [true, false].map(|boxes| {
        let start = instances.len();
        let some = all
            .iter()
            .filter(|t| matches!(t.shape, Shape::Box { .. }) == boxes);
        instances.extend(some.clone().map(|t| Instance::new(t, is_sign)));
        bounds.extend(some.map(Thing::bounds));
        let count = |n| u32::try_from(n).expect("fewer things than memory holds");
        (boxes, count(start)..count(instances.len()))
    })
}

#[allow(clippy::cast_precision_loss)] // A picture is never 2^24 pixels wide.
fn globals(
    view: &View,
    [width, height]: [u32; 2],
    grid: Grid,
    sun_shadow: u32,
    probes: &[Probe],
) -> Globals {
    let sun = view.to_sun.normalized().unwrap_or(Vec3::Y);
    let mut boxes = [ProbeBox::default(); PROBES];
    for (b, p) in boxes.iter_mut().zip(probes) {
        *b = ProbeBox::new(p);
    }
    Globals {
        picture_from_world: view.matrix(width as f32 / height as f32),
        eye: [view.eye.x, view.eye.y, view.eye.z],
        sight: view.sight,
        to_sun: [sun.x, sun.y, sun.z],
        sun_shadow,
        sky: SKY,
        probe_count: u32::try_from(probes.len().min(PROBES)).expect("a few"),
        sun: SUN,
        pad: 0,
        grid,
        probes: boxes,
    }
}

/// The group of the shadows and the lamps: the atlas, its sampler, the lamps, their clusters, the
/// views of the shadows, the cookies and their sampler.
fn shadow_group(
    device: &wgpu::Device,
    atlas: &Atlas,
    binner: &Binner,
    shadow_sampler: &wgpu::Sampler,
    cookie_sampler: &wgpu::Sampler,
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let storage = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only: true },
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    group(
        device,
        &[
            (
                ShaderStages::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                wgpu::BindingResource::TextureView(&atlas.pages),
            ),
            (
                ShaderStages::FRAGMENT,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                wgpu::BindingResource::Sampler(shadow_sampler),
            ),
            // Only the fragment stage: some devices have no storage in the vertex stage. With the
            // BRDF's tables these are the four that every device allows in a stage.
            (
                ShaderStages::FRAGMENT,
                storage,
                binner.lights.as_entire_binding(),
            ),
            (
                ShaderStages::FRAGMENT,
                storage,
                binner.clusters.as_entire_binding(),
            ),
            (
                ShaderStages::FRAGMENT,
                storage,
                atlas.views.as_entire_binding(),
            ),
            (
                ShaderStages::FRAGMENT,
                wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                wgpu::BindingResource::TextureView(&atlas.cookie_view),
            ),
            (
                ShaderStages::FRAGMENT,
                wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                wgpu::BindingResource::Sampler(cookie_sampler),
            ),
        ],
    )
}

fn instance_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("things"),
        size: (count * size_of::<Instance>()) as u64,
        // The culling on the graphics card reads them.
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST | BufferUsages::STORAGE,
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
    parts: &[(ShaderStages, wgpu::BindingType, wgpu::BindingResource<'_>)],
) -> (wgpu::BindGroupLayout, wgpu::BindGroup) {
    let layout: Vec<_> = (0..)
        .zip(parts)
        .map(
            |(binding, (visibility, ty, _))| wgpu::BindGroupLayoutEntry {
                binding,
                visibility: *visibility,
                ty: *ty,
                count: None,
            },
        )
        .collect();
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries: &layout,
    });
    let entries: Vec<_> = (0..)
        .zip(parts)
        .map(|(binding, (_, _, resource))| wgpu::BindGroupEntry {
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

/// How the shader finds the parts of a [`Point`], an [`Instance`] and a [`Paint`].
const VERTEX_BUFFERS: [wgpu::VertexBufferLayout<'static>; 3] = [
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Point>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3],
    },
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Instance>() as u64,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &wgpu::vertex_attr_array![
            3 => Float32x3, 4 => Float32, 5 => Float32x4, 6 => Float32x3, 7 => Unorm8x4,
            9 => Float32, 10 => Float32x2
        ],
    },
    wgpu::VertexBufferLayout {
        array_stride: size_of::<Paint>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![
            2 => Float32, 8 => Float32x2, 11 => Float32x2, 12 => Float32x4
        ],
    },
];

/// What a pass of the scene draws into, and how it loads and stores each, as its descriptor
/// says: for the tests.
#[cfg(test)]
#[derive(Debug, PartialEq)]
struct ScenePass {
    label: String,
    /// For each colour: whether it resolves, its load and its store.
    colors: Vec<(bool, wgpu::LoadOp<wgpu::Color>, wgpu::StoreOp)>,
    depth: Option<(wgpu::LoadOp<f32>, wgpu::StoreOp)>,
}

#[cfg(test)]
impl ScenePass {
    fn of(descriptor: &wgpu::RenderPassDescriptor<'_>) -> Self {
        Self {
            label: descriptor.label.unwrap_or_default().to_owned(),
            colors: descriptor
                .color_attachments
                .iter()
                .flatten()
                .map(|c| (c.resolve_target.is_some(), c.ops.load, c.ops.store))
                .collect(),
            depth: descriptor
                .depth_stencil_attachment
                .as_ref()
                .and_then(|d| d.depth_ops)
                .map(|ops| (ops.load, ops.store)),
        }
    }
}

/// What a pipeline that draws figures writes.
#[derive(Clone, Copy)]
enum Writes<'a> {
    /// Depth only, for the shadow map, from both sides and with one sample. With `cutout`, it
    /// drops what a mask cuts out, so that a hole casts no shadow.
    Shadow { cutout: bool },
    /// Depth only, as the picture would: for the first pass of culling, which reads nothing
    /// else. With `cutout`, it drops what a mask cuts out, so that a hole hides nothing.
    Depth { cutout: bool },
    /// These layers and depth: with three, light, normals and the surface.
    Colors(&'a [TextureFormat]),
}

/// A face of a cube, a [`Target::Capture`], is a mirrored picture: its triangles turn the other
/// way.
fn pipeline(
    device: &wgpu::Device,
    shader: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    vertex: &str,
    (target, samples): (Target, u32),
    writes: Writes<'_>,
    variant: Variant,
) -> wgpu::RenderPipeline {
    let colors = match writes {
        Writes::Colors(colors) => colors,
        Writes::Shadow { .. } | Writes::Depth { .. } => &[],
    };
    let blend = variant.blend.then_some(wgpu::BlendState::ALPHA_BLENDING);
    // Only light blends. A surface that lets the one behind show has no normal of its own.
    let targets: Vec<_> = (0..)
        .zip(colors)
        .map(|(i, &format)| {
            Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: if variant.blend && i > 0 {
                    wgpu::ColorWrites::empty()
                } else {
                    wgpu::ColorWrites::ALL
                },
            })
        })
        .collect();
    let entry = match writes {
        Writes::Shadow { cutout: false } | Writes::Depth { cutout: false } => None,
        Writes::Shadow { cutout: true } | Writes::Depth { cutout: true } => Some("cutout"),
        Writes::Colors(colors) if colors.len() > 1 => Some("fragment_layers"),
        Writes::Colors(_) => Some("fragment"),
    };
    let topology = match variant.topology {
        Topology::Triangles => wgpu::PrimitiveTopology::TriangleList,
        Topology::Lines => wgpu::PrimitiveTopology::LineList,
        Topology::Points => wgpu::PrimitiveTopology::PointList,
    };
    let shadow = matches!(writes, Writes::Shadow { .. });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(vertex),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vertex),
            compilation_options: Default::default(),
            buffers: &VERTEX_BUFFERS.map(Some),
        },
        primitive: wgpu::PrimitiveState {
            topology,
            // Shadows come from both sides: a face of a cube is a mirrored picture, and a thin
            // thing seen from its back still casts.
            cull_mode: (!shadow && !variant.double_sided).then_some(wgpu::Face::Back),
            front_face: if target == Target::Capture {
                wgpu::FrontFace::Cw
            } else {
                wgpu::FrontFace::Ccw
            },
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH,
            depth_write_enabled: Some(!variant.blend),
            depth_compare: Some(wgpu::CompareFunction::Less),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: if target == Target::Capture || shadow {
                1
            } else {
                samples
            },
            ..Default::default()
        },
        fragment: entry.map(|entry| wgpu::FragmentState {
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
    use crate::Beam;
    use crate::ibl::Cube;
    use crate::light::Lamp;
    use crate::stats::Times;
    use kepler_math::{Quat, Transform, Vec3};
    use std::mem::offset_of;
    use wgpu::naga;

    fn parsed() -> naga::Module {
        parsed_with(false)
    }

    fn parsed_with(areas: bool) -> naga::Module {
        let source = shader(areas);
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
        let (mut instances, mut bounds) = (vec![], vec![]);
        let first = parts(&mut instances, &mut bounds, &things, false);
        let then = parts(&mut instances, &mut bounds, &signs, true);
        assert_eq!(first, [(true, 0..2), (false, 2..4)]);
        assert_eq!(then, [(true, 4..5), (false, 5..6)]);
        let order: Vec<f32> = instances.iter().map(|i| i.center[0]).collect();
        assert_eq!(order, [1.0, 3.0, 0.0, 2.0, 5.0, 4.0]);
        // The sphere around each, in the same order.
        let around: Vec<f32> = bounds.iter().map(|b| b.0.x).collect();
        assert_eq!(around, order);
        // Nothing to draw is an empty part, not a missing one.
        let none = parts(&mut instances, &mut bounds, &[], true);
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
            positions: vec![Vec3::ZERO; vertices].into(),
            normals: vec![Vec3::Y; vertices].into(),
            indices: indices.into(),
            color: [10, 20, 30],
            uvs: vec![[0.5, 0.25]; vertices].into(),
            uvs1: vec![[0.75, 1.0]; vertices].into(),
            ..Figure::default()
        };
        let mut instances = vec![Instance::new(&thing(BOX, 0.0, false), false)];
        let figures = [
            figure(3, &[0, 1, 2], 1.0),
            Figure {
                colors: vec![[0.5, 0.25, 0.125, 1.0]; 4].into(),
                ..figure(4, &[0, 1, 2, 0, 2, 3], 2.0)
            },
        ];
        let mut asked = 0;
        let mut bounds = vec![];
        let all = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut instances,
            &mut bounds,
            Vec3::ZERO,
            true,
            |_| {
                asked += 1;
                set(asked)
            },
        );
        assert_eq!(
            bounds,
            figures.iter().map(Figure::bounds).collect::<Vec<_>>()
        );
        assert_eq!(all.points.len(), 7);
        assert_eq!(all.paint[6].uv, [0.5, 0.25]);
        assert_eq!(all.paint[6].uv1, [0.75, 1.0]);
        // White without colors of its own.
        assert_eq!(all.paint[0].color, [1.0; 4]);
        assert_eq!(all.paint[6].color, [0.5, 0.25, 0.125, 1.0]);
        assert_eq!(all.indices, [0, 1, 2, 0, 1, 2, 0, 2, 3]);
        let draws: Vec<_> = all
            .draws
            .iter()
            .map(|d| {
                (
                    d.indices.clone(),
                    d.base,
                    d.instances.clone(),
                    d.set.0[0],
                    d.look,
                )
            })
            .collect();
        let look = |i| u32::try_from(i * crate::texture::LOOK_STRIDE).unwrap();
        assert_eq!(
            draws,
            [
                (0..3, 0, 1..2, Some(1), look(1)),
                (3..9, 3, 2..3, Some(2), look(2))
            ]
        );
        let i = &instances[2];
        assert_eq!((i.center, i.size, i.half), ([2.0, 0.0, 0.0], [2.0; 3], 0.0));
        assert_eq!(i.color, [10, 20, 30, PLAIN]);
    }

    /// A set of pictures with this one first, read as by default.
    fn set(first: usize) -> Set {
        let read = crate::texture::read(&crate::Sampling::default());
        ([Some(first), None, None, None, None], [read; 5])
    }

    #[test]
    fn figures_that_blend_come_last_the_farthest_first() {
        let at = |x: f32, alpha| Figure {
            at: Transform {
                position: Vec3::X * x,
                rotation: Quat::IDENTITY,
            },
            positions: vec![Vec3::ZERO, Vec3::Y].into(),
            normals: vec![Vec3::Y; 2].into(),
            indices: vec![0, 1, 1].into(),
            alpha,
            ..Figure::default()
        };
        let figures = [
            at(1.0, Alpha::Blend),
            at(5.0, Alpha::Opaque),
            at(9.0, Alpha::Blend),
            at(3.0, Alpha::Mask { cutoff: 0.5 }),
            at(4.0, Alpha::Blend),
        ];
        let all = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut vec![],
            &mut vec![],
            Vec3::ZERO,
            true,
            |_| set(0),
        );
        let order: Vec<u32> = all.draws.iter().map(|d| d.instances.start).collect();
        assert_eq!(order, [1, 3, 2, 4, 0]);
        assert!(all.draws[2].variant.blend && !all.draws[1].variant.blend);
        // Each keeps the look of its own figure.
        assert_eq!(all.draws[2].look, Textures::offset(Some(2)));
        // Seen from the other side, the other way round.
        let eye = Vec3::X * 10.0;
        let all = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut vec![],
            &mut vec![],
            eye,
            true,
            |_| set(0),
        );
        let order: Vec<u32> = all.draws.iter().map(|d| d.instances.start).collect();
        assert_eq!(order, [1, 3, 0, 4, 2]);
    }

    /// Two blended parts with the same mesh at the same place, whose joints carry them past each
    /// other: the order follows where the pose puts them, not the unposed mesh.
    #[test]
    fn skinned_blends_sort_by_their_pose() {
        let shifted = |z: f32| {
            let mut m = [0.0; 16];
            (m[0], m[5], m[10], m[15], m[14]) = (1.0, 1.0, 1.0, 1.0, z);
            m
        };
        let part = |z: f32| Figure {
            positions: vec![Vec3::ZERO, Vec3::Y].into(),
            normals: vec![Vec3::Y; 2].into(),
            indices: vec![0, 1, 1].into(),
            alpha: Alpha::Blend,
            skin: Some(crate::Skin {
                matrices: vec![shifted(z)].into(),
                ..Default::default()
            }),
            ..Figure::default()
        };
        let order = |a: f32, b: f32| {
            let all = Figures::new(
                Figure::own_sphere,
                &[part(a), part(b)],
                &[],
                &mut vec![],
                &mut vec![],
                Vec3::ZERO,
                true,
                |_| set(0),
            );
            all.draws
                .iter()
                .map(|d| d.instances.start)
                .collect::<Vec<u32>>()
        };
        assert_eq!(order(2.0, 8.0), [1, 0], "the second is farther");
        assert_eq!(order(8.0, 2.0), [0, 1], "the first is farther");
    }

    /// An area light that shows casts no shadow, so it never joins the draw of a figure that
    /// does, even one with the same mesh and look, and its instances come after theirs.
    #[test]
    fn figures_that_cast_and_those_that_do_not_share_no_draw() {
        let figure = |x: f32| Figure {
            at: Transform {
                position: Vec3::X * x,
                rotation: Quat::IDENTITY,
            },
            positions: vec![Vec3::ZERO, Vec3::Y].into(),
            normals: vec![Vec3::Y; 2].into(),
            indices: vec![0, 1, 1].into(),
            ..Figure::default()
        };
        // Three of the same: those that cast come first.
        let figures = [figure(1.0), figure(2.0), figure(3.0)];
        let (mut instances, mut bounds) = (vec![], vec![]);
        let cast = |casting| {
            let all = Figures::new(
                Figure::own_sphere,
                &figures[..casting],
                &figures[casting..],
                &mut vec![],
                &mut vec![],
                Vec3::ZERO,
                true,
                |_| set(0),
            );
            all.draws
                .iter()
                .map(|d| d.instances.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(cast(figures.len()), vec![0..3]);
        assert_eq!(cast(1), [0..1, 1..3]);
        assert_eq!(cast(0), vec![0..3]);
        // The bounds follow the instances.
        Figures::new(
            Figure::own_sphere,
            &figures[..2],
            &figures[2..],
            &mut instances,
            &mut bounds,
            Vec3::ZERO,
            true,
            |_| set(0),
        );
        assert_eq!(instances.len(), 3);
        let xs: Vec<f32> = bounds.iter().map(|&(middle, _)| middle.x).collect();
        assert_eq!(xs, [1.0, 2.0, 3.0]);
        // The scene's figures and the area lights come apart, as a frame has them, and are never
        // copied into one list: the looks of the lights count on after the scene's.
        let scene = [figure(1.0), figure(2.0)];
        let lights = [Figure {
            emissive: [4.0; 3],
            ..figure(3.0)
        }];
        let all = Figures::new(
            Figure::own_sphere,
            &scene,
            &lights,
            &mut vec![],
            &mut vec![],
            Vec3::ZERO,
            false,
            |_| set(0),
        );
        let looks: Vec<u32> = all.draws.iter().map(|d| d.look).collect();
        let look = |i| Textures::offset(Some(i));
        assert_eq!(looks, [look(0), look(1), look(2)]);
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
    fn the_shader_gets_a_sun_of_length_one_and_its_cascades() {
        let view = View {
            eye: Vec3::new(1.0, 2.0, 3.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::new(0.0, 0.0, 5.0),
            shadows: 1024.0,
            sight: 70.0,
        };
        let globals = globals(&view, [400, 200], Grid::default(), 4, &[]);
        assert_eq!(globals.picture_from_world, view.matrix(2.0));
        assert_eq!(globals.to_sun, [0.0, 0.0, 1.0]);
        assert_eq!((globals.eye, globals.sight), ([1.0, 2.0, 3.0], 70.0));
        assert_eq!(globals.sun_shadow, 4);
        // A view without a sun has it straight above.
        let dark = View {
            to_sun: Vec3::ZERO,
            ..view
        };
        assert_eq!(
            super::globals(&dark, [1, 1], Grid::default(), 0, &[]).to_sun,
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

    /// A table in the shader's code is filled by each pixel for itself as `var<private>`, and
    /// copied at each index as a `const`: twenty times slower on Apple's GPUs. Tables go in buffers.
    #[test]
    fn the_shader_has_no_table_in_its_code() {
        let module = parsed();
        for (_, v) in module.global_variables.iter() {
            assert_ne!(v.space, naga::AddressSpace::Private, "{:?}", v.name);
        }
        for (_, c) in module.constants.iter() {
            let inner = &module.types[c.ty].inner;
            assert!(
                !matches!(inner, naga::TypeInner::Array { .. }),
                "{:?}",
                c.name
            );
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
            ("eye", offset_of!(Globals, eye)),
            ("sight", offset_of!(Globals, sight)),
            ("to_sun", offset_of!(Globals, to_sun)),
            ("sun_shadow", offset_of!(Globals, sun_shadow)),
            ("sky", offset_of!(Globals, sky)),
            ("probe_count", offset_of!(Globals, probe_count)),
            ("sun", offset_of!(Globals, sun)),
            ("pad", offset_of!(Globals, pad)),
            ("grid", offset_of!(Globals, grid)),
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
            ("cos_outer", offset_of!(Lamp, cos_outer)),
            ("sin_outer", offset_of!(Lamp, sin_outer)),
            ("shadow", offset_of!(Lamp, shadow)),
            ("cookie", offset_of!(Lamp, cookie)),
            ("across", offset_of!(Lamp, across)),
            ("shape", offset_of!(Lamp, shape)),
            ("up", offset_of!(Lamp, up)),
            ("radius", offset_of!(Lamp, radius)),
        ];
        assert_eq!(found, expected);
        assert_eq!(span as usize, size_of::<Lamp>());
        let (grid, span) = self::members(&module, "Grid");
        let found: Vec<_> = grid
            .iter()
            .map(|m| (m.name.as_deref().unwrap(), m.offset as usize))
            .collect();
        let expected = [
            ("eye_from_world", offset_of!(Grid, eye_from_world)),
            ("half", offset_of!(Grid, half)),
            ("first", offset_of!(Grid, first)),
            ("count", offset_of!(Grid, count)),
            ("culled", offset_of!(Grid, culled)),
            ("pad", offset_of!(Grid, pad)),
            ("edge", offset_of!(Grid, edge)),
        ];
        assert_eq!(found, expected);
        assert_eq!(span as usize, size_of::<Grid>());
        let probes = members.iter().find(|m| m.name.as_deref() == Some("probes"));
        let room = &module.types[probes.unwrap().ty].inner;
        let size = naga::ArraySize::Constant((PROBES as u32).try_into().unwrap());
        assert!(
            matches!(room, naga::TypeInner::Array { size: s, .. } if *s == size),
            "{room:?}"
        );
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
        let [point, instance, paint] = VERTEX_BUFFERS;
        let offsets = |buffer: &wgpu::VertexBufferLayout<'_>| -> Vec<usize> {
            buffer
                .attributes
                .iter()
                .map(|a| a.offset as usize)
                .collect()
        };
        assert_eq!(
            offsets(&point),
            [offset_of!(Point, position), offset_of!(Point, normal)]
        );
        assert_eq!(
            offsets(&paint),
            [
                offset_of!(Paint, end),
                offset_of!(Paint, uv),
                offset_of!(Paint, uv1),
                offset_of!(Paint, color)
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
        let given: Vec<_> = point
            .attributes
            .iter()
            .chain(paint.attributes)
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

    /// A view of the shadows finds the sphere of each figure by its instance: blends are drawn
    /// after the others, so a figure's draw isn't at its place in the list.
    #[test]
    fn a_view_of_the_shadows_draws_each_figure_that_it_sees_also_a_blend() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.set_lights(&[Light {
            at: Vec3::new(0.0, 3.0, 4.0),
            color: [255; 3],
            strength: 1.0,
            reach: 6.0,
            beam: crate::Beam::Around,
            shadows: true,
            cookie: None,
        }]);
        let near = Figure {
            at: Transform {
                position: Vec3::new(0.0, 1.0, 4.0),
                rotation: Quat::IDENTITY,
            },
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y].into(),
            normals: vec![Vec3::Z; 3].into(),
            indices: vec![0, 1, 2].into(),
            alpha: crate::Alpha::Blend,
            ..Figure::default()
        };
        let far = Figure {
            at: Transform {
                position: Vec3::new(400.0, 0.0, 0.0),
                rotation: Quat::IDENTITY,
            },
            alpha: crate::Alpha::Opaque,
            ..near.clone()
        };
        let drawn = renderer.prepare(&gpu, VIEW.eye, &[], &[], &[near, far]);
        // The blend is drawn last.
        let instances: Vec<_> = drawn
            .figures
            .draws
            .iter()
            .map(|d| d.instances.clone())
            .collect();
        assert_eq!(instances, [1..2, 0..1]);
        renderer.write_lamps(&gpu, &VIEW, 1.0, false);
        let casting = renderer.write_casters(&gpu, &drawn);
        assert_eq!(casting.len(), 4 + 6, "the sun's cascades and a cube");
        let drawn_figures: Vec<u32> = casting
            .iter()
            .flat_map(|c| c.figures.iter())
            .map(|(f, _)| drawn.figures.draws[*f].instances.start)
            .collect();
        // The near one in some views, the far one in none.
        assert!(drawn_figures.contains(&0), "{drawn_figures:?}");
        assert!(!drawn_figures.contains(&1), "{drawn_figures:?}");
    }

    /// A triangle at `x`, the same mesh each time but in its own buffers, as a loader gives it.
    fn triangle(x: f32) -> Figure {
        Figure {
            at: Transform {
                position: Vec3::new(x, 0.0, 4.0),
                rotation: Quat::IDENTITY,
            },
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y].into(),
            normals: vec![Vec3::Z; 3].into(),
            indices: vec![0, 1, 2].into(),
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].into(),
            ..Figure::default()
        }
    }

    #[test]
    fn figures_with_the_same_mesh_and_look_share_one_draw() {
        let red = Texture {
            size: [1, 1],
            rgba: vec![255, 0, 0, 255].into(),
        };
        let figures = [
            triangle(0.0),
            // Its colour and material are in its instance, so it still shares.
            Figure {
                color: [10, 20, 30],
                material: Material::metal(0.2),
                ..triangle(1.0)
            },
            // Another mesh.
            Figure {
                positions: vec![Vec3::ZERO, Vec3::X, Vec3::Z].into(),
                ..triangle(2.0)
            },
            // Another picture.
            Figure {
                base_color: Some(red.clone()),
                ..triangle(3.0)
            },
            // Another look.
            Figure {
                emissive: [1.0, 0.0, 0.0],
                ..triangle(4.0)
            },
            // Another pipeline.
            Figure {
                double_sided: true,
                ..triangle(5.0)
            },
            Figure {
                base_color: Some(red),
                ..triangle(6.0)
            },
            triangle(7.0),
            // Blends are each alone, sorted by their own distance.
            Figure {
                alpha: Alpha::Blend,
                ..triangle(8.0)
            },
            Figure {
                alpha: Alpha::Blend,
                ..triangle(9.0)
            },
        ];
        let pictures = |f: &Figure| set(f.base_color.as_ref().map_or(0, |t| t.rgba.len()));
        let (mut instances, mut bounds) = (vec![], vec![]);
        let all = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut instances,
            &mut bounds,
            Vec3::ZERO,
            true,
            pictures,
        );
        let draws: Vec<(Range<u32>, u32)> = all
            .draws
            .iter()
            .map(|d| (d.instances.clone(), d.look))
            .collect();
        let look = Textures::offset;
        assert_eq!(
            draws,
            [
                (0..3, look(Some(0))),
                (3..4, look(Some(2))),
                (4..6, look(Some(3))),
                (6..7, look(Some(4))),
                (7..8, look(Some(5))),
                (9..10, look(Some(9))),
                (8..9, look(Some(8))),
            ]
        );
        // The vertices of each draw are sent once.
        assert_eq!(all.points.len(), 3 * 7);
        // Each instance and its sphere are those of one figure, in the order of the draw.
        let x: Vec<f32> = instances.iter().map(|i| i.center[0]).collect();
        assert_eq!(x, [0.0, 1.0, 7.0, 2.0, 3.0, 6.0, 4.0, 5.0, 8.0, 9.0]);
        let spheres: Vec<f32> = bounds.iter().map(|b| b.0.x).collect();
        let middle = triangle(0.0).bounds().0.x;
        let expected: Vec<f32> = x.iter().map(|x| x + middle).collect();
        assert_eq!(spheres, expected);
        assert_eq!(instances[1].color[..3], [10, 20, 30]);
        assert_eq!(instances[1].material, [0.2, 1.0]);
        // Without instancing, each figure has a draw.
        let alone = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut vec![],
            &mut vec![],
            Vec3::ZERO,
            false,
            pictures,
        );
        assert_eq!(alone.draws.len(), figures.len());
        assert!(alone.draws.iter().all(|d| d.instances.len() == 1));
    }

    /// Blends share with none, so grouping never compares them: 50 clones of one blend cost no
    /// comparison, not 50 × 49 / 2. 50 opaque clones share one draw, and each after the first
    /// is compared once, with that draw.
    #[test]
    fn grouping_never_compares_blends() {
        let group = |alpha: Alpha| {
            let figures = vec![
                Figure {
                    alpha,
                    ..triangle(0.0)
                };
                50
            ];
            let kinds = figures.iter().enumerate().map(|(index, figure)| Alike {
                figure,
                index,
                set: set(0),
                look: Look::of(figure),
                variant: Variant::of(figure),
                casts: true,
            });
            let mut compared = 0;
            let sizes: Vec<usize> = grouped(kinds, true, |a, b| {
                compared += 1;
                a.shares(b)
            })
            .iter()
            .map(|(_, members)| members.len())
            .collect();
            (compared, sizes)
        };
        assert_eq!(group(Alpha::Blend), (0, vec![1; 50]));
        assert_eq!(group(Alpha::Opaque), (49, vec![50]));
    }

    /// Clones of one mesh share by a pointer test, without reading their vertices: 600 instances
    /// of a mesh cost its vertices once a frame, not 600 times. NaN equals nothing, not even
    /// itself, so only that test finds these alike. Equal vertices elsewhere still share.
    #[test]
    fn clones_of_a_mesh_share_without_reading_its_vertices() {
        let unread: Arc<[Vec3]> = vec![Vec3::new(f32::NAN, 0.0, 0.0); 3].into();
        let clone = |x: f32| Figure {
            positions: unread.clone(),
            normals: unread.clone(),
            ..triangle(x)
        };
        let copy = |x: f32| {
            let t = triangle(x);
            Figure {
                positions: t.positions.to_vec().into(),
                normals: t.normals.to_vec().into(),
                ..t
            }
        };
        let figures = [clone(0.0), copy(1.0), clone(2.0), copy(3.0)];
        let kinds = figures.iter().enumerate().map(|(index, figure)| Alike {
            figure,
            index,
            set: set(0),
            look: Look::of(figure),
            variant: Variant::of(figure),
            casts: true,
        });
        let sizes: Vec<usize> = grouped(kinds, true, |a, b| a.shares(b))
            .iter()
            .map(|(_, members)| members.len())
            .collect();
        assert_eq!(sizes, [2, 2]);
    }

    /// The sphere of a mesh is found once for its draw, and each instance moves, turns and
    /// scales it as its own [`Figure::bounds`] would.
    #[test]
    fn each_instance_of_a_shared_draw_has_its_own_sphere() {
        let mesh = triangle(0.0);
        let figures: Vec<Figure> = (0..4_u8)
            .map(|i| {
                let i = f32::from(i);
                Figure {
                    at: Transform {
                        position: Vec3::new(i, -i, 2.0 * i),
                        rotation: Quat::from_axis_angle(Vec3::Y, i),
                    },
                    scale: 0.5 + i,
                    ..mesh.clone()
                }
            })
            .collect();
        let (mut instances, mut bounds) = (vec![], vec![]);
        let all = Figures::new(
            Figure::own_sphere,
            &figures,
            &[],
            &mut instances,
            &mut bounds,
            Vec3::ZERO,
            true,
            |_| set(0),
        );
        assert_eq!(all.draws.len(), 1);
        let own: Vec<(Vec3, f32)> = figures.iter().map(Figure::bounds).collect();
        assert_eq!(bounds, own);
        // Without positions, a sphere of radius zero where it stands.
        let empty = Figure {
            positions: Arc::from([]),
            normals: Arc::from([]),
            ..figures[3].clone()
        };
        assert_eq!(empty.bounds(), (empty.at.position, 0.0));
    }

    /// In A1, B, A2, where A1 and A2 share a draw, A2 draws before B. Where A2 and B are at
    /// exactly the same depth, A2 shows with instancing, and B without. A machine without a
    /// graphics card checks only the order of the draws, and that both pictures draw.
    #[test]
    fn a_shared_draw_draws_before_the_next_at_the_same_depth() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the pixels of equal depth: {e}");
                (Gpu::noop(), false)
            }
        };
        let red = [255, 0, 0];
        let green = [0, 255, 0];
        // The eye looks along z, so every point of each square is at the same depth. Without
        // normals each shows its colour as it is.
        let unlit = |at: Vec3, color| Figure {
            normals: vec![Vec3::ZERO; 4].into(),
            ..square(at, 2.0, color)
        };
        let a1 = unlit(Vec3::new(-3.0, -1.0, 6.0), [0, 0, 255]);
        let a2 = unlit(Vec3::new(0.0, -1.0, 6.0), red);
        // The same square from other indices, so it shares with neither.
        let b = Figure {
            indices: vec![2, 1, 0, 3, 1, 2].into(),
            ..unlit(Vec3::new(0.0, -1.0, 6.0), green)
        };
        let figures = [a1, b, a2];
        let order = |instanced: bool| -> Vec<u32> {
            let all = Figures::new(
                Figure::own_sphere,
                &figures,
                &[],
                &mut vec![],
                &mut vec![],
                Vec3::ZERO,
                instanced,
                |_| set(0),
            );
            all.draws.iter().map(|d| d.look).collect()
        };
        let look = |i| Textures::offset(Some(i));
        assert_eq!(order(true), [look(0), look(1)]);
        assert_eq!(order(false), [look(0), look(1), look(2)]);
        let view = View {
            eye: Vec3::ZERO,
            target: Vec3::Z,
            ..VIEW
        };
        let middle = |instanced: bool| {
            let size = [64, 64];
            let canvas = crate::Canvas::new(&gpu, size);
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.instanced = instanced;
            renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &[], &[], &figures);
            let pixels = canvas.read(&gpu).unwrap();
            // A2 and B cover the pixels left of the middle, a bit above it.
            let at = 4 * (28 * 64 + 26);
            [pixels[at], pixels[at + 1], pixels[at + 2]]
        };
        let (shared, alone) = (middle(true), middle(false));
        if draws {
            assert!(shared[0] > 100 && shared[1] < 50, "A2 shows: {shared:?}");
            assert!(alone[1] > 100 && alone[0] < 50, "B shows: {alone:?}");
        }
    }

    /// Culling adds a first pass to the scene, which stores its depth. Three triangles can't pay
    /// for that on a 32 by 16 picture, so the picture draws them in one pass. On a picture of one
    /// pixel they can, and it draws in two.
    #[test]
    fn culling_runs_only_where_it_may_pay() {
        let gpu = Gpu::noop();
        let figures = [triangle(0.0), triangle(1.0), triangle(2.0)];
        let draw = |size, occlusion| {
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            // Each view of the shadows draws them in one call.
            renderer.casters_culled = false;
            let canvas = crate::Canvas::new(&gpu, size);
            renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
            renderer
        };
        for (size, picture) in [([32, 16], 1), ([1, 1], 2)] {
            let stats = draw(size, Culling::Auto).stats().clone();
            assert_eq!(stats.draw_calls, picture + stats.shadow_views, "{size:?}");
        }
        // Culling is opt-in: on an M1 Max, `Auto` still made the street slower, see #755.
        assert_eq!(
            Renderer::new(&gpu, crate::Canvas::FORMAT).occlusion,
            Culling::Off
        );
        assert_eq!(Culling::default(), Culling::Off);
    }

    /// With culling off, or on but not wanted, a frame is what it was before culling existed:
    /// one pass of the scene, which clears the depth and stores it only for the post passes, and
    /// discards its samples once resolved. No pass of culling runs, no pyramid is made and no
    /// answer is asked of the card.
    #[test]
    fn a_frame_without_culling_is_as_before_culling_existed() {
        use crate::post::COLOR;
        use wgpu::{LoadOp, StoreOp};
        let gpu = Gpu::noop();
        let figures = [triangle(0.0), triangle(1.0), triangle(2.0)];
        let sky = {
            let [r, g, b] = SKY.map(f64::from);
            wgpu::Color { r, g, b, a: 1.0 }
        };
        let resolved = |clear| (true, LoadOp::Clear(clear), StoreOp::Discard);
        let mut passes = Passes::default();
        passes.copy(COLOR, COLOR, 1.0);
        for post in [false, true] {
            // Three triangles can't pay for culling on 32 by 16 pixels.
            for occlusion in [Culling::Off, Culling::Auto] {
                let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
                renderer.casters_culled = false;
                renderer.set_measured(&gpu, true);
                renderer.occlusion = occlusion;
                if post {
                    renderer.set_post(&gpu, Some(&passes)).unwrap();
                }
                let canvas = crate::Canvas::new(&gpu, [32, 16]);
                for _ in 0..3 {
                    renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
                    gpu.wait().unwrap();
                }
                let (colors, store) = if post {
                    let clear = wgpu::Color::TRANSPARENT;
                    (
                        vec![resolved(sky), resolved(clear), resolved(clear)],
                        StoreOp::Store,
                    )
                } else {
                    (vec![resolved(sky)], StoreOp::Discard)
                };
                let scene = ScenePass {
                    label: "picture".to_owned(),
                    colors,
                    depth: Some((LoadOp::Clear(1.0), store)),
                };
                let case = format!("{occlusion:?}, post {post}");
                assert_eq!(renderer.scene_passes, [scene], "{case}");
                let stats = renderer.stats();
                assert!(!stats.culling.on, "{case}");
                let Times::Measured { parts, .. } = &stats.times else {
                    panic!("{case}: {:?}", stats.times);
                };
                let culls = [EARLY, SCENE_EARLY, PYRAMID, LATE];
                assert!(
                    parts.iter().all(|(n, _)| !culls.contains(&n.as_str())),
                    "{case}: {parts:?}"
                );
                assert_eq!(renderer.culler.bytes(), 0, "{case}: no pyramid");
                assert!(renderer.culler.asked_nothing(), "{case}");
            }
        }
    }

    /// A game, or a sample that compares, can turn culling on and off again. By default it is
    /// off, also where it would pay.
    #[test]
    fn culling_set_off_draws_in_one_pass_where_it_would_pay() {
        let gpu = Gpu::noop();
        let figures = [triangle(0.0), triangle(1.0), triangle(2.0)];
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.casters_culled = false;
        let canvas = crate::Canvas::new(&gpu, [1, 1]);
        let mut pictures = vec![];
        renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
        pictures.push(renderer.stats().draw_calls - renderer.stats().shadow_views);
        for culling in [Culling::Auto, Culling::Off, Culling::Always] {
            renderer.set_culling(culling);
            renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
            let stats = renderer.stats();
            pictures.push(stats.draw_calls - stats.shadow_views);
        }
        assert_eq!(pictures, [1, 2, 1, 2]);
    }

    /// The stats say what culling chose and what the card said of it, and time each of its
    /// passes alone: so a card on which culling saves nothing shows why.
    #[test]
    fn the_stats_say_what_culling_chose_and_time_each_of_its_passes() {
        let gpu = Gpu::noop();
        let figures = [triangle(0.0), triangle(1.0), triangle(2.0)];
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.casters_culled = false;
        renderer.set_measured(&gpu, true);
        renderer.set_culling(Culling::Auto);
        let canvas = crate::Canvas::new(&gpu, [1, 1]);
        let draw = |renderer: &mut Renderer| {
            for _ in 0..3 {
                renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
                gpu.wait().unwrap();
            }
            renderer.stats().clone()
        };
        let stats = draw(&mut renderer);
        let culled = stats.culling;
        assert!(culled.on && culled.resting == 0, "{culled:?}");
        assert_eq!(culled.hideable, 3);
        // The first pass writes the depth, which the pyramid reads, and no colour.
        let depth = 4 * u64::from(SAMPLES);
        assert_eq!(culled.cost, 2 * depth);
        // This card draws nothing, so its draws say that none of the three showed.
        let heard = crate::Heard {
            instances: 3,
            early: 0,
            late: 0,
            hidden: 3,
            paid: true,
        };
        assert_eq!(culled.heard, Some(heard));
        let Times::Measured { parts, .. } = &stats.times else {
            panic!("{:?}", stats.times);
        };
        let names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [
                "clusters",
                "shadows",
                "cull, early",
                "scene, early",
                crate::cull::PYRAMID,
                "cull, late",
                "scene"
            ]
        );
        renderer.set_culling(Culling::Off);
        let culled = draw(&mut renderer).culling;
        assert!(!culled.on && culled.hideable == 0, "{culled:?}");
        // What the card said last stays, to read.
        assert_eq!(culled.heard, Some(heard));
    }

    /// 400 triangles side by side could pay for culling on a 32 by 32 picture, if they were
    /// hidden. The card says that none was, so the next frames draw in one pass.
    #[test]
    fn culling_that_hides_nothing_switches_itself_off() {
        let Ok(gpu) = pollster::block_on(Gpu::new()) else {
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "SKIPPED: the card answers nothing");
            return;
        };
        let figures: Vec<Figure> = (0..400_u16)
            .map(|i| {
                let (column, row) = (f32::from(i % 20), f32::from(i / 20));
                let mut f = triangle(0.0);
                f.at.position = Vec3::new(column * 0.08 - 0.8, row * 0.08 - 0.8, 4.0);
                f.scale = 0.05;
                f
            })
            .collect();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.casters_culled = false;
        renderer.set_culling(Culling::Auto);
        let canvas = crate::Canvas::new(&gpu, [32, 32]);
        let (mut pictures, mut choices) = (vec![], vec![]);
        for _ in 0..3 {
            renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
            gpu.wait().unwrap();
            let stats = renderer.stats();
            pictures.push(stats.draw_calls - stats.shadow_views);
            choices.push((
                stats.culling.on,
                stats.culling.heard.map(|h| (h.hidden, h.paid)),
            ));
        }
        assert_eq!(pictures, [2, 1, 1]);
        // The stats say why: the card heard of the first frame that it hid nothing.
        assert_eq!(choices[0], (true, None));
        assert_eq!(choices[1], (false, Some((0, false))));
        assert_eq!(renderer.stats().culling.resting, crate::cull::RETRY - 2);
    }

    /// An instanced draw counts the triangles of each of its instances.
    #[test]
    fn the_stats_count_each_instance_of_a_shared_draw() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [32, 16]);
        let figures = [triangle(0.0), triangle(1.0), triangle(2.0)];
        // Every view of the shadows draws them all.
        renderer.casters_culled = false;
        // With culling on the card, the picture draws each batch twice: what was visible in the
        // last frame, then what shows now. The triangles count each instance once.
        for (instanced, occlusion, picture, draws) in [
            (true, false, 1, 1),
            (false, false, 3, 3),
            (true, true, 2, 1),
        ] {
            renderer.instanced = instanced;
            renderer.occlusion = if occlusion {
                Culling::Always
            } else {
                Culling::Off
            };
            renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
            let stats = renderer.stats();
            // The picture and each view of the shadows.
            let views = 1 + stats.shadow_views;
            let expected = (picture + draws * stats.shadow_views, 3 * u64::from(views));
            assert_eq!((stats.draw_calls, stats.triangles), expected, "{instanced}");
        }
    }

    /// Within a draw, a view of the shadows keeps only the instances that it sees.
    #[test]
    fn a_view_of_the_shadows_draws_only_the_instances_that_it_sees() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.set_lights(&[Light {
            at: Vec3::new(0.0, 3.0, 4.0),
            color: [255; 3],
            strength: 1.0,
            reach: 6.0,
            beam: crate::Beam::Around,
            shadows: true,
            cookie: None,
        }]);
        let figures = [triangle(0.0), triangle(400.0), triangle(1.0)];
        let drawn = renderer.prepare(&gpu, VIEW.eye, &[], &[], &figures);
        assert_eq!(drawn.figures.draws.len(), 1);
        renderer.write_lamps(&gpu, &VIEW, 1.0, false);
        let casting = renderer.write_casters(&gpu, &drawn);
        let seen: Vec<usize> = casting
            .iter()
            .flat_map(|c| c.figures.iter())
            .map(|(f, range)| {
                assert_eq!(*f, 0);
                range.len()
            })
            .collect();
        assert!(seen.contains(&2), "{seen:?}");
        assert!(seen.iter().all(|&n| n <= 2), "{seen:?}");
        renderer.casters_culled = false;
        let casting = renderer.write_casters(&gpu, &drawn);
        let all = |c: &Casting| matches!(&c.figures[..], [(0, range)] if range.len() == 3);
        assert!(casting.iter().all(all));
    }

    /// Instancing changes no pixel: the same figures, drawn each alone and in shared draws, with
    /// shadows, pictures and blends. A machine without a graphics card checks only the calls.
    #[test]
    fn instancing_changes_no_pixel() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the pixels of instancing: {e}");
                (Gpu::noop(), false)
            }
        };
        let checks = Texture {
            size: [2, 2],
            rgba: vec![
                255, 255, 255, 255, 40, 40, 40, 255, 40, 40, 40, 255, 255, 255, 255, 255,
            ]
            .into(),
        };
        let mut figures = vec![];
        for i in 0..40_u8 {
            let x = f32::from(i % 8) - 3.5;
            let z = 3.0 + f32::from(i / 8);
            let mut f = triangle(x);
            f.at.position.z = z;
            f.at.rotation = Quat::from_axis_angle(Vec3::Y, f32::from(i) * 0.3);
            f.color = [100 + i * 3, 200 - i * 2, 120];
            f.scale = 0.8;
            f.double_sided = true;
            if i % 3 == 0 {
                f.base_color = Some(checks.clone());
            }
            if i % 7 == 0 {
                f.alpha = Alpha::Blend;
                f.opacity = 0.5;
            }
            figures.push(f);
        }
        let floor = Thing {
            shape: Shape::Box {
                half: Vec3::new(10.0, 0.1, 10.0),
            },
            at: Transform {
                position: Vec3::new(0.0, -0.6, 5.0),
                rotation: Quat::IDENTITY,
            },
            color: [180; 3],
            squares: false,
            glow: 0.0,
            material: Material::PLAIN,
        };
        let view = View {
            eye: Vec3::new(0.0, 2.0, -2.0),
            target: Vec3::new(0.0, 0.0, 5.0),
            to_sun: Vec3::new(0.3, 1.0, -0.4),
            ..VIEW
        };
        let picture = |instanced: bool| {
            let canvas = crate::Canvas::new(&gpu, [192, 128]);
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.instanced = instanced;
            renderer.set_lights(&[Light {
                at: Vec3::new(0.0, 3.0, 4.0),
                color: [255, 220, 180],
                strength: 4.0,
                reach: 8.0,
                beam: crate::Beam::Around,
                shadows: true,
                cookie: None,
            }]);
            let frame = canvas.frame();
            renderer.draw_with_figures(&gpu, &frame, &view, &[floor], &[], &figures);
            canvas.read(&gpu).unwrap()
        };
        let (shared, alone) = (picture(true), picture(false));
        if draws {
            assert!(shared == alone, "instancing changed the picture");
            assert!(
                shared.chunks(4).any(|p| p[0] > 150 && p[1] < 150),
                "the figures show"
            );
        }
    }

    /// A square of `side` metres facing the eye, at `at`.
    fn square(at: Vec3, side: f32, color: [u8; 3]) -> Figure {
        Figure {
            at: Transform {
                position: at,
                rotation: Quat::IDENTITY,
            },
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(1.0, 1.0, 0.0)].into(),
            normals: vec![-Vec3::Z; 4].into(),
            indices: vec![0, 1, 2, 2, 1, 3].into(),
            scale: side,
            color,
            double_sided: true,
            ..Figure::default()
        }
    }

    /// A wall hides most of a crowd. Some peek out at its edges, some stand in front, one
    /// blends. Over frames the eye moves, so that hidden ones show and the other way round, and
    /// each picture with culling on the card is the one without, to the last bit.
    #[test]
    fn culling_on_the_card_never_hides_what_shows() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the pixels of culling: {e}");
                (Gpu::noop(), false)
            }
        };
        culling_draws_as_without(&gpu, draws);
    }

    /// A card without `first_instance` in indirect draws, as a browser: each batch is a draw.
    #[test]
    fn culling_without_first_instance_draws_each_batch_alone() {
        let gpu = Gpu::noop_without_timestamps();
        assert!(
            !gpu.device
                .features()
                .contains(wgpu::Features::INDIRECT_FIRST_INSTANCE)
        );
        culling_draws_as_without(&gpu, false);
    }

    /// The scene of [`culling_on_the_card_never_hides_what_shows`]. Without `draws`, the device
    /// draws nothing: wgpu still checks each call.
    fn culling_draws_as_without(gpu: &Gpu, draws: bool) {
        let mut figures = vec![square(Vec3::new(-4.0, -2.0, 6.0), 8.0, [90, 90, 100])];
        for i in 0..400_u16 {
            let (column, row) = (f32::from(i % 20), f32::from(i / 20));
            let at = Vec3::new(column * 0.5 - 5.0, row * 0.25 - 2.5, 8.0 + f32::from(i % 7));
            let [a, b] = [i % 200, i % 120].map(|n| u8::try_from(n).expect("small"));
            let mut f = square(at, 0.3, [55 + a, 250 - b, 120]);
            if i % 3 == 0 {
                // Another mesh, so another batch.
                f.positions = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::new(0.7, 1.2, 0.0)].into();
            }
            figures.push(f);
        }
        figures.push(square(Vec3::new(-0.5, -0.5, 3.0), 0.4, [250, 40, 40]));
        let mut glass = square(Vec3::new(0.2, 0.0, 4.0), 1.0, [40, 40, 250]);
        glass.alpha = Alpha::Blend;
        glass.opacity = 0.5;
        figures.push(glass);
        let canvas = crate::Canvas::new(gpu, [160, 96]);
        let renderer = |occlusion| {
            let mut renderer = Renderer::new(gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            renderer
        };
        let (mut all, mut culled) = (renderer(Culling::Off), renderer(Culling::Always));
        let mut hidden = 0;
        for eye in [
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(3.0, 1.0, -1.0),
            Vec3::new(-6.0, 0.5, 0.0),
            Vec3::new(0.0, 0.0, -2.0),
        ] {
            let view = View {
                eye,
                target: Vec3::new(0.0, 0.0, 8.0),
                ..VIEW
            };
            let picture = |renderer: &mut Renderer| {
                renderer.draw_with_figures(gpu, &canvas.frame(), &view, &[], &[], &figures);
                canvas.read(gpu).unwrap()
            };
            let (expected, got) = (picture(&mut all), picture(&mut culled));
            let [_, late] = culled.culler.drawn(gpu);
            if !draws {
                continue;
            }
            let wrong = expected
                .chunks(4)
                .zip(got.chunks(4))
                .filter(|(a, b)| a != b);
            assert_eq!(
                wrong.count(),
                0,
                "culling changed pixels, seen from {eye:?}"
            );
            assert!(got.chunks(4).any(|p| p[1] > 200), "the crowd shows");
            hidden = hidden.max(figures.len() - 1 - late as usize);
        }
        if draws {
            assert!(hidden > 100, "the wall hides most of the crowd: {hidden}");
        }
    }

    /// Of two figures at the same depth, the first wins, as without culling: also when it comes
    /// into view over one that was visible in the last frame, and in the still frame after.
    #[test]
    fn culling_keeps_the_order_on_depth_ties() {
        // Without a card, a device that draws nothing still checks each call.
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the order of culling: {e}");
                (Gpu::noop(), false)
            }
        };
        let at = Vec3::new(-1.0, -1.0, 4.0);
        let red = |at| square(at, 2.0, [250, 40, 40]);
        let green = square(at, 2.0, [40, 250, 40]);
        let canvas = crate::Canvas::new(&gpu, [64, 64]);
        let renderer = |occlusion: Culling| {
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            renderer
        };
        let (mut all, mut culled) = (renderer(Culling::Off), renderer(Culling::Always));
        // Red is first. It starts out of view, then moves onto green and stays.
        for (frame, red_at) in [Vec3::new(-50.0, 0.0, 4.0), at, at].into_iter().enumerate() {
            let figures = [red(red_at), green.clone()];
            let picture = |renderer: &mut Renderer| {
                renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
                canvas.read(&gpu).unwrap()
            };
            // A device that draws nothing reads black: the same pixels, where red can't win.
            let (expected, got) = (picture(&mut all), picture(&mut culled));
            let wrong = expected
                .chunks(4)
                .zip(got.chunks(4))
                .filter(|(a, b)| a != b);
            assert_eq!(wrong.count(), 0, "culling changed pixels in frame {frame}");
            // The middle of the picture, where both are.
            let middle = &got[(32 * 64 + 32) * 4..][..3];
            let red_wins = middle[0] > middle[1] + 30;
            assert_eq!(red_wins, draws && frame > 0, "frame {frame}: {middle:?}");
        }
    }

    /// The first pass of culling is there for the depth alone, so it shades nothing: each of its
    /// pipelines writes no colour, and only those of masks run a fragment shader, to cut their
    /// holes. A mask that cuts away all of a wall hides nothing behind it, as without culling.
    #[test]
    fn the_first_pass_of_culling_draws_the_depth_alone() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the holes of culling: {e}");
                (Gpu::noop(), false)
            }
        };
        let green = square(Vec3::new(-0.5, -0.5, 6.0), 1.0, [40, 250, 40]);
        let mut wall = square(Vec3::new(-3.0, -3.0, 4.0), 6.0, [250, 40, 40]);
        wall.alpha = Alpha::Mask { cutoff: 0.5 };
        wall.opacity = 0.0;
        let mut line = square(Vec3::new(2.0, 2.0, 6.0), 0.5, [40, 40, 250]);
        line.topology = Topology::Lines;
        line.indices = vec![0, 1, 2, 3].into();
        let figures = [green, wall, line];
        let canvas = crate::Canvas::new(&gpu, [64, 64]);
        let renderer = |occlusion: Culling| {
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            renderer
        };
        let (mut all, mut culled) = (renderer(Culling::Off), renderer(Culling::Always));
        for frame in 0..3 {
            let picture = |renderer: &mut Renderer| {
                renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
                canvas.read(&gpu).unwrap()
            };
            let (expected, got) = (picture(&mut all), picture(&mut culled));
            let wrong = expected
                .chunks(4)
                .zip(got.chunks(4))
                .filter(|(a, b)| a != b);
            assert_eq!(wrong.count(), 0, "culling changed pixels in frame {frame}");
            let middle = &got[(32 * 64 + 32) * 4..][..3];
            let green_shows = middle[1] > middle[0] + 30;
            assert_eq!(green_shows, draws, "frame {frame}: {middle:?}");
        }
        assert!(all.depth_pipelines.is_empty());
        // Things, the green square, the wall and the line.
        let made: Vec<_> = culled.depth_pipelines.keys().copied().collect();
        let double = Variant {
            double_sided: true,
            ..Variant::default()
        };
        let lines = Variant {
            topology: Topology::Lines,
            ..double
        };
        assert_eq!(
            made,
            [
                (Variant::default(), false),
                (double, false),
                (double, true),
                (lines, false),
            ]
        );
    }

    /// Far away, a step of the depth buffer is half a metre, so the depth that the culling reads
    /// back may be nearer than the wall that wrote it. Small figures just in front of a far wall,
    /// some at its very depth and drawn before it, still show, as without culling.
    #[test]
    fn culling_keeps_small_figures_just_in_front_of_a_far_wall() {
        let (gpu, draws) = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => (gpu, true),
            Err(e) => {
                use std::io::Write;
                let _ = writeln!(std::io::stderr(), "SKIPPED the far pixels of culling: {e}");
                (Gpu::noop(), false)
            }
        };
        let wall = 879.0;
        let mut figures = vec![];
        // Each a few pixels wide, from 1 to 64 centimetres in front of the wall.
        for i in 0..64_u8 {
            let (column, row) = (f32::from(i % 8), f32::from(i / 8));
            let gap = f32::from(i + 1) * 0.01;
            let at = Vec3::new(column * 0.2 - 0.8, row * 0.2 - 0.8, wall - gap);
            figures.push(square(at, 0.05, [40 + i * 3, 250 - i * 2, 60]));
        }
        figures.push(square(Vec3::new(-10.0, -10.0, wall), 20.0, [90, 90, 100]));
        let canvas = crate::Canvas::new(&gpu, [128, 128]);
        let renderer = |occlusion| {
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            renderer
        };
        let (mut all, mut culled) = (renderer(Culling::Off), renderer(Culling::Always));
        let view = View {
            eye: Vec3::ZERO,
            target: Vec3::Z,
            angle: 0.002,
            sight: 2000.0,
            ..VIEW
        };
        for frame in 0..3 {
            let picture = |renderer: &mut Renderer| {
                renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &[], &[], &figures);
                canvas.read(&gpu).unwrap()
            };
            let (expected, got) = (picture(&mut all), picture(&mut culled));
            let wrong = expected
                .chunks(4)
                .zip(got.chunks(4))
                .filter(|(a, b)| a != b);
            assert_eq!(wrong.count(), 0, "culling changed pixels in frame {frame}");
            if draws {
                // The haze makes the wall blue grey, and the figures greener.
                let green = expected.chunks(4).filter(|p| p[1] > p[2]).count();
                assert!(green > 300, "the figures show: {green} pixels");
            }
        }
    }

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
            positions: vec![Vec3::ZERO; vertices].into(),
            normals: vec![Vec3::Y; vertices].into(),
            indices: (0..u32::try_from(vertices).unwrap()).collect(),
            color: [1, 2, 3],
            uvs: vec![[0.0; 2]; vertices].into(),
            ..Figure::default()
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
        // Lamps of every kind.
        let lights: Vec<Light> = (0..10u8)
            .map(|i| Light {
                at: Vec3::new(f32::from(i), 1.0, 0.0),
                color: [255, 200, 100],
                strength: 1.0,
                reach: 4.0,
                beam: if i == 9 {
                    Beam::Parallel { toward: -Vec3::Y }
                } else if i % 2 == 0 {
                    Beam::Around
                } else {
                    Beam::Cone {
                        toward: -Vec3::Y,
                        inner: 0.3,
                        outer: 0.6,
                    }
                },
                shadows: false,
                cookie: None,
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

    /// Each count of samples, with post effects and without, with culling and an area light,
    /// and back: wgpu checks every pipeline against its pass, also on CI.
    #[test]
    fn each_count_of_samples_draws_with_post_effects_and_without() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        assert_eq!(renderer.samples(), 4);
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        let things = [thing(BOX, 0.0, true), thing(BALL, 1.0, false)];
        let figures = [square(Vec3::new(0.0, 0.0, 4.0), 1.0, [200, 200, 200])];
        let area = Light {
            beam: Beam::Disc {
                toward: -Vec3::Y,
                radius: 0.5,
                visible: true,
            },
            ..lamp(Vec3::new(0.0, 2.0, 0.0), false)
        };
        renderer.set_lights(&[area]);
        renderer.occlusion = Culling::Always;
        let mut chosen = vec![];
        for asked in [1, 0, 3, 8, 2, 4, 1] {
            let samples = renderer.set_samples(&gpu, asked);
            assert_eq!(samples, renderer.samples());
            assert!(samples <= asked.max(1) && SAMPLE_COUNTS.contains(&samples));
            chosen.push(samples);
            for post in [None, Some(Passes::default())] {
                renderer.set_post(&gpu, post.as_ref()).unwrap();
                let frame = canvas.frame();
                renderer.draw_with_figures(&gpu, &frame, &VIEW, &things, &things[..1], &figures);
                // The layers and the depth have as many samples as asked, the colour none with 1.
                let pixels = 64 * 32;
                let own = renderer.target_bytes() - renderer.culler.bytes();
                let layers = match (&renderer.post, &renderer.layers) {
                    (Some(post), _) => post.bytes(),
                    (None, Some((size, n, color, depth))) => {
                        assert_eq!((*size, *n), ([64, 32], samples));
                        assert_eq!(color.is_some(), samples > 1);
                        assert_eq!(depth.texture().sample_count(), samples);
                        bytes(depth.texture()) + color.as_ref().map_or(0, |c| bytes(c.texture()))
                    }
                    (None, None) => panic!("no layers"),
                };
                if post.is_none() {
                    let color = if samples > 1 { 4 } else { 0 };
                    assert_eq!(layers, pixels * (4 + color) * u64::from(samples));
                }
                assert!(own >= layers);
            }
        }
        // Every card can do 1 and 4.
        assert_eq!((chosen[0], chosen[1], chosen[5], chosen[6]), (1, 1, 4, 1));
    }

    /// A lamp that casts shadows: a bulb, or a spot down.
    fn lamp(at: Vec3, spot: bool) -> Light {
        Light {
            at,
            color: [255, 255, 255],
            strength: 1.0,
            reach: 3.0,
            beam: if spot {
                Beam::Cone {
                    toward: -Vec3::Y,
                    inner: 0.3,
                    outer: 0.6,
                }
            } else {
                Beam::Around
            },
            shadows: true,
            cookie: None,
        }
    }

    #[test]
    fn the_stats_count_what_a_known_scene_draws() {
        let gpu = Gpu::noop();
        let view = View {
            eye: Vec3::new(0.0, 5.0, 10.0),
            target: Vec3::ZERO,
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        };
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        // Boxes and round things are a draw each, with all their instances.
        let things = [
            thing(BOX, 0.0, false),
            thing(BOX, 2.0, false),
            thing(BOX, 4.0, false),
            thing(BALL, -2.0, false),
            thing(CAPSULE, -4.0, false),
        ];
        let figure = Figure {
            positions: vec![Vec3::ZERO; 4].into(),
            normals: vec![Vec3::Y; 4].into(),
            indices: vec![0, 1, 2, 0, 2, 3].into(),
            color: [1, 2, 3],
            ..Figure::default()
        };
        let moon = Light {
            beam: Beam::Parallel { toward: -Vec3::Y },
            shadows: false,
            ..lamp(Vec3::ZERO, false)
        };
        renderer.set_lights(&[
            moon,
            // In sight: a cube of six views and one view.
            lamp(Vec3::new(1.0, 1.0, 0.0), false),
            lamp(Vec3::new(-1.0, 2.0, 0.0), true),
            // Behind the eye: neither in sight nor in the shadows.
            lamp(Vec3::new(0.0, 5.0, 30.0), false),
        ]);
        let signs = [thing(BOX, 0.0, false)];
        let figures = [figure];
        // First every shadow view draws everything.
        renderer.casters_culled = false;
        // Each figure is one draw, not one in each pass of the culling.
        renderer.occlusion = Culling::Off;
        renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &things, &signs, &figures);
        let stats = renderer.stats().clone();
        let (cube, round) = (
            cube().indices.len() as u64 / 3,
            capsule().indices.len() as u64 / 3,
        );
        let views = crate::shadow::CASCADES as u32 + 6 + 1;
        assert_eq!((stats.lights, stats.shadow_views), (3, views));
        // The picture: boxes, round things, the figure and the sign. Each shadow view: the same
        // without the sign.
        let scene = 3 * cube + 2 * round + 2;
        assert_eq!(stats.draw_calls, 4 + 3 * views);
        assert_eq!(stats.triangles, scene + cube + scene * u64::from(views));
        assert_eq!((stats.fullest_cluster, &stats.times), (None, &Times::Off));
        // Then each draws only what may cast into it, and the stats count that.
        renderer.casters_culled = true;
        renderer.draw_with_figures(&gpu, &canvas.frame(), &view, &things, &signs, &figures);
        let culled = renderer.stats().clone();
        let drawn = renderer.prepare(&gpu, view.eye, &things, &signs, &figures);
        renderer.write_lamps(&gpu, &view, 2.0, true);
        let (mut draws, mut triangles) = (4, scene + cube);
        for c in renderer.write_casters(&gpu, &drawn) {
            for (boxes, some) in c.things.iter().filter(|(_, some)| !some.is_empty()) {
                draws += 1;
                triangles += if *boxes { cube } else { round } * some.len() as u64;
            }
            draws += u32::try_from(c.figures.len()).unwrap();
            triangles += 2 * c.figures.len() as u64;
        }
        assert_eq!((culled.draw_calls, culled.triangles), (draws, triangles));
        assert!(culled.draw_calls < stats.draw_calls, "{culled:?}");
        assert_eq!(culled.shadow_views, views);
        // The layers grow with the frame, by four samples of colour and depth for each pixel.
        let wide = crate::Canvas::new(&gpu, [128, 32]);
        renderer.draw(&gpu, &wide.frame(), &view, &[]);
        let more = renderer.stats();
        assert_eq!(
            more.target_bytes - stats.target_bytes,
            64 * 32 * (4 + 4) * SAMPLES as u64
        );
        assert_eq!((more.draw_calls, more.triangles), (0, 0));
    }

    /// The culling's copy of the depth and its pyramid are targets too.
    #[test]
    fn the_target_bytes_count_the_depth_pyramid_of_the_culling() {
        let gpu = Gpu::noop();
        let canvas = crate::Canvas::new(&gpu, [64, 32]);
        let figures = [square(Vec3::new(0.0, 0.0, 4.0), 1.0, [200, 200, 200])];
        let target_bytes = |occlusion: Culling| {
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            renderer.occlusion = occlusion;
            renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
            renderer.stats().target_bytes
        };
        let pyramid = target_bytes(Culling::Always) - target_bytes(Culling::Off);
        // At least the copy of the depth, four bytes for each pixel.
        assert!(pyramid >= 64 * 32 * 4, "{pyramid}");
    }

    #[test]
    fn lines_and_points_count_as_draws_without_triangles_or_shadows() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [32, 16]);
        renderer.set_lights(&[lamp(Vec3::new(0.0, 1.0, 0.0), false)]);
        let figures = [crate::Topology::Lines, crate::Topology::Points].map(|topology| Figure {
            positions: vec![Vec3::ZERO, Vec3::X].into(),
            normals: vec![Vec3::Y; 2].into(),
            // As many as two triangles have.
            indices: vec![0, 1, 0, 1, 0, 1].into(),
            topology,
            ..Figure::default()
        });
        renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &[], &[], &figures);
        let stats = renderer.stats();
        assert!(stats.shadow_views > 0, "{stats:?}");
        // Two figures can't pay for a second pass of the scene: each is drawn once.
        assert_eq!((stats.draw_calls, stats.triangles), (2, 0));
    }

    /// The card answers a few frames late, for each pass it ran.
    fn measured(gpu: &Gpu, renderer: &mut Renderer) -> Stats {
        let canvas = crate::Canvas::new(gpu, [32, 16]);
        let things = [thing(BOX, 0.0, false)];
        renderer.set_lights(&[lamp(Vec3::new(1.0, 1.0, 0.0), false)]);
        for _ in 0..3 {
            renderer.draw(gpu, &canvas.frame(), &VIEW, &things);
            gpu.wait().unwrap();
        }
        renderer.stats().clone()
    }

    #[test]
    fn measured_frames_time_each_pass_and_read_the_clusters() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.set_measured(&gpu, true);
        let stats = measured(&gpu, &mut renderer);
        let Times::Measured { parts, .. } = &stats.times else {
            panic!("{:?}", stats.times);
        };
        let names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["clusters", "shadows", "scene"]);
        // This card draws nothing, so its clusters are empty.
        assert_eq!(stats.fullest_cluster, Some(0));
        // With post effects, each stage and the pass to the frame.
        let mut passes = Passes::default();
        passes.copy(crate::post::COLOR, crate::post::COLOR, 1.0);
        renderer.set_post(&gpu, Some(&passes)).unwrap();
        let stats = measured(&gpu, &mut renderer);
        let Times::Measured { parts, .. } = &stats.times else {
            panic!("{:?}", stats.times);
        };
        assert_eq!(parts.len(), 5, "{parts:?}");
        assert_eq!(parts.last().unwrap().0, "present");
        // Every pixel reading every lamp has no clusters to read.
        renderer.culled = false;
        assert_eq!(measured(&gpu, &mut renderer).fullest_cluster, None);
        renderer.set_measured(&gpu, false);
        assert_eq!(measured(&gpu, &mut renderer).times, Times::Off);
    }

    #[test]
    fn without_timestamps_the_times_are_missing_and_the_clusters_still_come() {
        let gpu = Gpu::noop_without_timestamps();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        renderer.set_measured(&gpu, true);
        let stats = measured(&gpu, &mut renderer);
        assert_eq!(
            (stats.times, stats.fullest_cluster),
            (Times::Missing, Some(0))
        );
    }

    /// Figures of every kind: each topology, both sides, a mask and a blend, every picture with
    /// samplers of each kind, into the frame, the layers of post effects and a probe.
    fn every_kind_of_figure() -> Vec<Figure> {
        use crate::{Filter, Sampling, Samplings, Wrap};
        let picture = crate::Texture {
            size: [2, 2],
            rgba: vec![128; 16].into(),
        };
        let square = Figure {
            positions: vec![Vec3::ZERO, Vec3::X, Vec3::new(1.0, 0.0, 1.0), Vec3::Z].into(),
            normals: vec![Vec3::Y; 4].into(),
            indices: vec![0, 1, 2, 0, 2, 3].into(),
            uvs: vec![[0.0; 2]; 4].into(),
            uvs1: vec![[1.0; 2]; 4].into(),
            colors: vec![[1.0, 0.5, 0.5, 0.5]; 4].into(),
            ..Figure::default()
        };
        let clamped = Sampling {
            set: 1,
            transform: [0.0, 1.0, 0.5, -1.0, 0.0, 0.25],
            wrap: [Wrap::Clamp, Wrap::Mirror],
            magnify: Filter::Nearest,
            minify: Filter::Nearest,
            mipmaps: None,
            strength: 0.5,
        };
        let pictured = Figure {
            base_color: Some(picture.clone()),
            normal: Some(picture.clone()),
            surface: Some(picture.clone()),
            occlusion: Some(picture.clone()),
            emissive_map: Some(picture),
            emissive: [1.0, 0.5, f32::NAN],
            sampling: Samplings {
                normal: clamped,
                occlusion: Sampling {
                    mipmaps: Some(Filter::Nearest),
                    ..clamped
                },
                ..Samplings::default()
            },
            ..square.clone()
        };
        vec![
            square.clone(),
            Figure {
                alpha: Alpha::Mask { cutoff: 0.5 },
                ..pictured.clone()
            },
            Figure {
                alpha: Alpha::Blend,
                double_sided: true,
                ..pictured
            },
            Figure {
                alpha: Alpha::Blend,
                opacity: 0.5,
                ..square.clone()
            },
            Figure {
                topology: Topology::Lines,
                normals: vec![Vec3::ZERO; 4].into(),
                indices: vec![0, 1, 2, 3].into(),
                ..square.clone()
            },
            Figure {
                topology: Topology::Points,
                indices: vec![0, 1, 2, 3].into(),
                ..square
            },
        ]
    }

    #[test]
    fn every_kind_of_figure_is_valid_in_each_target() {
        let gpu = Gpu::noop();
        let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
        let canvas = crate::Canvas::new(&gpu, [32, 32]);
        let things = [thing(BOX, 0.0, true)];
        let figures = every_kind_of_figure();
        let room = Probe::room(Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 3.0, 2.0), 0.5);
        renderer.set_probes(&[room]);
        renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &things, &things, &figures);
        // The default of each target, which a mask shares, and four others: a blend from both sides,
        // a blend, lines and points.
        assert_eq!(renderer.pipelines.len(), 3 * 5);
        // A sampler for the pictures read as by default, and one each for the two others.
        assert_eq!(renderer.textures.samplers(), 3);
        let mut passes = Passes::default();
        passes.copy(crate::post::COLOR, crate::post::COLOR, 1.0);
        renderer.set_post(&gpu, Some(&passes)).unwrap();
        renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &things, &[], &figures);
        // More looks than there was room for: the groups that named the old buffer are made again.
        let many: Vec<Figure> = figures.iter().cycle().take(40).cloned().collect();
        renderer.draw_with_figures(&gpu, &canvas.frame(), &VIEW, &things, &[], &many);
        assert_eq!(renderer.pipelines.len(), 3 * 5, "made once");
    }

    #[test]
    fn a_look_keeps_only_numbers_that_the_shader_can_use() {
        let figure = Figure {
            emissive: [2.0, -1.0, f32::NAN],
            opacity: 3.0,
            alpha: Alpha::Mask {
                cutoff: f32::INFINITY,
            },
            ..Figure::default()
        };
        let look = crate::texture::Look::of(&figure);
        assert_eq!(look.emissive, [2.0, 0.0, 0.0]);
        assert_eq!((look.opacity, look.cutoff, look.blend), (1.0, 0.0, 0.0));
        let plain = crate::texture::Look::of(&Figure::default());
        assert_eq!(plain, crate::texture::Look::PLAIN);
        let blend = crate::texture::Look::of(&Figure {
            alpha: Alpha::Blend,
            opacity: f32::NAN,
            ..Figure::default()
        });
        assert_eq!((blend.opacity, blend.cutoff, blend.blend), (0.0, -1.0, 1.0));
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
        let g = globals(&VIEW, [1, 1], Grid::default(), 0, &renderer.probes);
        assert_eq!(g.probe_count, 1);
        assert_eq!(g.probes[0], ProbeBox::new(&b));
        assert_eq!(g.probes[1], ProbeBox::default());
    }

    /// Also on a machine without a graphics card, where nothing else reads the shader. Arrays of
    /// cubes are all it needs beyond the least, and WebGPU has them.
    #[test]
    fn the_shader_is_valid() {
        for areas in [false, true] {
            let module = parsed_with(areas);
            let needs = naga::valid::Capabilities::CUBE_ARRAY_TEXTURES;
            naga::valid::Validator::new(Default::default(), needs)
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&shader(areas))));
        }
    }

    /// The code of area lights costs registers on every pixel, also where none reaches, so the
    /// shader of a frame without them has none of it.
    #[test]
    fn only_the_shader_with_area_lights_has_their_code() {
        let names = |areas: bool| -> Vec<String> {
            let module = parsed_with(areas);
            module
                .functions
                .iter()
                .filter_map(|(_, f)| f.name.clone())
                .collect()
        };
        let (plain, areas) = (names(false), names(true));
        for f in [
            "polygon_of",
            "form_factors",
            "ltc_at",
            "spiral",
            "plane_depth",
        ] {
            assert!(!plain.iter().any(|n| n == f), "{f} in {plain:?}");
            assert!(areas.iter().any(|n| n == f), "{f} not in {areas:?}");
        }
    }

    /// Switching presets while drawing: the targets of the stages a preset turns off are freed.
    mod presets {
        use super::*;
        use crate::post::{Platform, Presets, Stages};

        const POST: &str = "
            [[stage]]
            use = \"gtao\"
            [[stage]]
            use = \"bloom\"
            [[stage]]
            use = \"tone_map\"
        ";

        const PRESETS: &str = "
            [preset.low]
            samples = 1
            shadow_pages = 1
            stage.gtao = { on = false }
            stage.bloom = { on = false }
            [preset.high]
            samples = 4
            shadow_pages = 3
            [preset.none]
            samples = 1
            shadow_pages = 1
            stage.gtao = { on = false }
            stage.bloom = { on = false }
            stage.tone_map = { on = false }
        ";

        /// Many switches, and the bytes of the targets come back to the same level for each preset.
        #[test]
        fn switching_presets_many_times_frees_what_each_turns_off() {
            let gpu = Gpu::noop();
            let stages = Stages::built_in();
            let presets = Presets::new(PRESETS, POST).unwrap();
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            let canvas = crate::Canvas::new(&gpu, [64, 32]);
            let things = [thing(BOX, 0.0, true)];
            let mut seen: BTreeMap<String, u64> = BTreeMap::new();
            for round in 0..20 {
                for name in ["high", "low", "none"] {
                    let preset = presets.get(name, Platform::Desktop).unwrap();
                    let samples = renderer.set_preset(&gpu, &preset, &stages).unwrap();
                    assert_eq!(samples, preset.samples);
                    assert_eq!(renderer.shadow_budget(), preset.shadows);
                    assert_eq!(renderer.has_post(), name != "none");
                    renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
                    let bytes = renderer.stats().target_bytes;
                    let first = *seen.entry(name.into()).or_insert(bytes);
                    assert_eq!(bytes, first, "{name} in round {round}");
                }
            }
            // High holds GTAO's and bloom's targets, and more shadow pages.
            assert!(
                seen["high"] > seen["low"] && seen["low"] > seen["none"],
                "{seen:?}"
            );
        }

        /// Presets that differ only in their stages: each stage turned off frees its own
        /// targets, with the samples and the shadows the same.
        #[test]
        fn turning_one_stage_off_frees_its_targets() {
            const SAME: &str = "
                [preset.all]
                [preset.no_gtao]
                stage.gtao = { on = false }
                [preset.no_bloom]
                stage.bloom = { on = false }
            ";
            let gpu = Gpu::noop();
            let stages = Stages::built_in();
            let presets = Presets::new(SAME, POST).unwrap();
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            let canvas = crate::Canvas::new(&gpu, [64, 32]);
            let things = [thing(BOX, 0.0, true)];
            let mut seen: BTreeMap<String, u64> = BTreeMap::new();
            for round in 0..5 {
                for name in ["all", "no_gtao", "all", "no_bloom"] {
                    let preset = presets.get(name, Platform::Desktop).unwrap();
                    renderer.set_preset(&gpu, &preset, &stages).unwrap();
                    renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
                    let bytes = renderer.stats().target_bytes;
                    let first = *seen.entry(name.into()).or_insert(bytes);
                    assert_eq!(bytes, first, "{name} in round {round}");
                }
            }
            assert!(
                seen["all"] > seen["no_gtao"] && seen["all"] > seen["no_bloom"],
                "{seen:?}"
            );
        }

        /// What the card itself holds: the buffers and textures alive, and their bytes, as wgpu
        /// counts them, come back to the same level for each preset after many switches. Only a
        /// real card counts, and the noop device says zero, so CI's machine checks only the calls.
        #[test]
        fn switching_presets_many_times_frees_the_buffers_and_textures_on_the_card() {
            let (gpu, counts) = match pollster::block_on(Gpu::new()) {
                Ok(gpu) => (gpu, true),
                Err(e) => {
                    use std::io::Write;
                    let _ = writeln!(
                        std::io::stderr(),
                        "SKIPPED the live buffers and textures: {e}"
                    );
                    (Gpu::noop(), false)
                }
            };
            let live = || {
                let hal = gpu.device().get_internal_counters().hal;
                [
                    hal.buffers.read(),
                    hal.textures.read(),
                    hal.buffer_memory.read(),
                    hal.texture_memory.read(),
                ]
            };
            const BOTH: &str = "
                [preset.low]
                samples = 1
                shadow_pages = 1
                stage.gtao = { on = false }
                stage.bloom = { on = false }
                [preset.high]
                samples = 4
                shadow_pages = 3
                [preset.none]
                samples = 1
                shadow_pages = 1
                stage.gtao = { on = false }
                stage.bloom = { on = false }
                stage.tone_map = { on = false }
                [preset.all]
                [preset.no_gtao]
                stage.gtao = { on = false }
                [preset.no_bloom]
                stage.bloom = { on = false }
            ";
            let stages = Stages::built_in();
            let presets = Presets::new(BOTH, POST).unwrap();
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            let canvas = crate::Canvas::new(&gpu, [64, 32]);
            let things = [thing(BOX, 0.0, true)];
            let mut seen: BTreeMap<String, [isize; 4]> = BTreeMap::new();
            for round in 0..10 {
                for name in ["high", "low", "none", "all", "no_gtao", "all", "no_bloom"] {
                    let preset = presets.get(name, Platform::Desktop).unwrap();
                    renderer.set_preset(&gpu, &preset, &stages).unwrap();
                    renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
                    // wgpu frees what a submitted frame used once the card is done with it.
                    gpu.wait().unwrap();
                    let now = live();
                    let first = *seen.entry(name.into()).or_insert(now);
                    assert_eq!(now, first, "{name} in round {round}");
                }
            }
            // wgpu counts at all, so that equal levels mean something.
            assert_eq!(seen["none"][1] > 0, counts, "{seen:?}");
            if !counts {
                return;
            }
            let textures = |name: &str| seen[name][1];
            assert!(
                textures("high") > textures("low") && textures("low") > textures("none"),
                "{seen:?}"
            );
            assert!(
                textures("all") > textures("no_gtao") && textures("all") > textures("no_bloom"),
                "{seen:?}"
            );
        }

        /// From no post effects to some with the same samples: the scene's own layers go.
        #[test]
        fn post_effects_free_the_layers_of_the_scene_without_them() {
            let gpu = Gpu::noop();
            let stages = Stages::built_in();
            let presets = Presets::new(PRESETS, POST).unwrap();
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            let canvas = crate::Canvas::new(&gpu, [64, 32]);
            let things = [thing(BOX, 0.0, true)];
            let none = presets.get("none", Platform::Desktop).unwrap();
            let low = presets.get("low", Platform::Desktop).unwrap();
            assert_eq!(none.samples, low.samples);
            renderer.set_preset(&gpu, &none, &stages).unwrap();
            renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
            assert!(renderer.layers.is_some());
            renderer.set_preset(&gpu, &low, &stages).unwrap();
            assert!(renderer.layers.is_none());
            renderer.draw(&gpu, &canvas.frame(), &VIEW, &things);
            assert!(renderer.layers.is_none());
        }

        /// A preset whose stages are wrong changes nothing.
        #[test]
        fn a_preset_that_fails_changes_nothing() {
            let gpu = Gpu::noop();
            let presets = Presets::new(PRESETS, POST).unwrap();
            let mut renderer = Renderer::new(&gpu, crate::Canvas::FORMAT);
            let high = presets.get("high", Platform::Desktop).unwrap();
            renderer
                .set_preset(&gpu, &high, &Stages::built_in())
                .unwrap();
            let e = renderer
                .set_preset(
                    &gpu,
                    &presets.get("low", Platform::Web).unwrap(),
                    &Stages::default(),
                )
                .unwrap_err();
            assert!(e.to_string().contains("no post stage `tone_map`"), "{e}");
            assert!(renderer.has_post());
            assert_eq!(renderer.samples(), 4);
            assert_eq!(renderer.shadow_budget().pages, 3);
        }
    }
}
