use super::*;
use crate::view::face_matrix;
use wgpu::util::DeviceExt;

const ROUGHNESS: [f32; 6] = [0.0, 0.1, 0.25, 0.5, 0.75, 1.0];
const VIEWS: [f32; 5] = [1.0, 0.8, 0.5, 0.25, 0.05];

fn white(roughness: f32, metalness: f32) -> Surface {
    Surface {
        normal: Vec3::Y,
        color: [1.0; 3],
        roughness,
        metalness,
    }
}

/// The white furnace of the light around: a white surface in a white world gives back all of
/// it, whatever its roughness, its metalness and the angle it is seen at. The split sum alone
/// keeps as little as `1 - ln 2` of it on the roughest metal.
#[test]
fn a_white_surface_in_a_white_world_gives_back_all_of_it() {
    let mut worst = 0.0_f32;
    for roughness in ROUGHNESS {
        for metalness in [0.0, 0.3, 0.7, 1.0] {
            for nv in VIEWS {
                let s = white(roughness, metalness);
                for c in around_light(&s, nv, [1.0; 3], [1.0; 3]) {
                    worst = worst.max((c - 1.0).abs());
                }
                // Half as much light gives back half as much.
                let half = around_light(&s, nv, [0.5; 3], [0.5; 3]);
                assert!(half.iter().all(|c| (c - 0.5).abs() < 1e-3), "{half:?}");
            }
        }
    }
    assert!(worst < 1e-3, "{worst}");
    let [scale, bias] = brdf::split_sum(1.0, 1.0);
    assert!(
        scale + bias < 0.75,
        "the split sum alone loses light: {}",
        scale + bias
    );
}

/// A surface of a colour gives back less than a white one, never more, and a metal takes its
/// colour.
#[test]
fn a_coloured_surface_gives_back_less_and_a_metal_takes_its_colour() {
    for roughness in ROUGHNESS {
        for metalness in [0.0, 0.5, 1.0] {
            for nv in VIEWS {
                let s = Surface {
                    color: [0.9, 0.5, 0.1],
                    ..white(roughness, metalness)
                };
                let given = around_light(&s, nv, [1.0; 3], [1.0; 3]);
                assert!(
                    given.iter().all(|c| *c <= 1.0 + 1e-3 && *c >= 0.0),
                    "{given:?}"
                );
                assert!(given[0] > given[1] && given[1] > given[2], "{given:?}");
            }
        }
    }
    // The shine of a smooth metal is the mirrored light, in its colour.
    let gold = Surface {
        color: [1.0, 0.7, 0.3],
        ..white(0.0, 1.0)
    };
    let given = around_light(&gold, 1.0, [1.0, 0.0, 0.0], [0.0; 3]);
    assert!(
        (given[0] - 1.0).abs() < 0.05 && given[1] == 0.0,
        "{given:?}"
    );
}

#[test]
fn a_direction_and_its_place_on_a_cube_are_inverses() {
    for face in 0..6 {
        for uv in [[0.5, 0.5], [0.1, 0.2], [0.9, 0.7], [0.01, 0.99]] {
            let d = direction(face, uv);
            assert!((d.length() - 1.0).abs() < 1e-5);
            let (back, at) = place(d);
            assert_eq!(back, face, "{uv:?}");
            assert!(
                (at[0] - uv[0]).abs() < 1e-5 && (at[1] - uv[1]).abs() < 1e-5,
                "{at:?}"
            );
        }
    }
    assert_eq!(place(Vec3::X).0, 0);
    assert_eq!(place(-Vec3::Z).0, 5);
    // Up the picture is up the world on the sides.
    assert!(direction(4, [0.5, 0.0]).y > 0.5);
}

/// Where a capture draws a point, a lookup in that direction reads it: the faces of
/// [`face_matrix`] are those of [`direction`].
#[test]
fn a_capture_draws_a_point_where_its_direction_reads_it() {
    let at = Vec3::new(0.5, 1.5, -2.0);
    for point in [
        Vec3::new(4.0, 1.0, -2.5),
        Vec3::new(0.0, 5.0, -1.0),
        Vec3::new(-3.0, -2.0, -2.5),
        Vec3::new(1.0, 2.0, 3.0),
        Vec3::new(0.2, 1.0, -9.0),
    ] {
        let (face, [u, v]) = place(point - at);
        let [x, y] = project(face_matrix(at, face), point);
        // From -1 to 1 up, to 0 to 1 down.
        let drawn = [(x + 1.0) / 2.0, (1.0 - y) / 2.0];
        assert!(
            (drawn[0] - u).abs() < 1e-5 && (drawn[1] - v).abs() < 1e-5,
            "{point:?}: drawn at {drawn:?}, read at {:?}",
            [u, v]
        );
    }
}

/// Where a point lands in a picture, from -1 to 1 across and up.
fn project(m: crate::view::Matrix, p: Vec3) -> [f32; 2] {
    let p = [p.x, p.y, p.z, 1.0];
    let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum());
    [out[0] / out[3], out[1] / out[3]]
}

/// The pixel of a face of `size` pixels that a direction falls on.
#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn pixel(d: Vec3, size: u32) -> (usize, [u32; 2]) {
    let (face, [u, v]) = place(d);
    let at = |t: f32| ((t * size as f32) as u32).min(size - 1);
    (face, [at(u), at(v)])
}

const ROOM: Probe = Probe {
    at: Vec3::new(1.0, 1.2, -0.5),
    low: Vec3::new(-4.0, 0.0, -3.0),
    high: Vec3::new(4.0, 3.0, 3.0),
    fade: 0.5,
};

/// A mirror floor in a room, seen from its door: the floor at (1, 0, 0) shows a point of the
/// back wall. The probe saw that point from elsewhere, so the mirrored direction alone points at
/// another part of its cube. Box projection reads the pixel where the probe drew it.
#[test]
fn a_point_of_the_room_reflects_at_the_pixel_where_the_probe_saw_it() {
    let eye = Vec3::new(1.5, 1.6, 2.5);
    let floor = Vec3::new(1.0, 0.0, 0.0);
    let way = (floor - eye).normalized().unwrap();
    let mirror = Vec3::new(way.x, -way.y, way.z);
    // Where the mirrored ray meets the back wall at z = -3.
    let t = (ROOM.low.z - floor.z) / mirror.z;
    let wall = floor + mirror * t;
    assert!(
        wall.y > 0.0 && wall.y < ROOM.high.y && wall.x.abs() < 4.0,
        "{wall:?}"
    );

    let looked = box_projected(floor, mirror, &ROOM);
    assert!((looked - (wall - ROOM.at)).length() < 1e-4, "{looked:?}");
    // The pixel of the capture that drew the wall there.
    let (face, [u, v]) = place(wall - ROOM.at);
    let [x, y] = project(face_matrix(ROOM.at, face), wall);
    let drawn = [(x + 1.0) / 2.0, (1.0 - y) / 2.0];
    assert!((drawn[0] - u).abs() < 1e-5 && (drawn[1] - v).abs() < 1e-5);
    assert_eq!(pixel(looked, PROBE_SIZE), pixel(wall - ROOM.at, PROBE_SIZE));
    // Without box projection, the mirror would show another pixel, far from it.
    let (plain, [px, py]) = pixel(mirror, PROBE_SIZE);
    let (face, [wx, wy]) = pixel(wall - ROOM.at, PROBE_SIZE);
    assert!(plain != face || px.abs_diff(wx) + py.abs_diff(wy) > 10);

    // Along an axis, and out of each face of the box.
    for (d, there) in [
        (Vec3::X, Vec3::new(4.0, 1.0, 0.0)),
        (-Vec3::Y, Vec3::new(0.0, 0.0, 0.0)),
        (Vec3::Z, Vec3::new(0.0, 1.0, 3.0)),
    ] {
        let p = Vec3::new(0.0, 1.0, 0.0);
        assert!((box_projected(p, d, &ROOM) - (there - ROOM.at)).length() < 1e-4);
    }
}

/// Points on the box's upper faces and just outside it, in the probe's fade, with the place where
/// each looks: where the ray leaves the box.
const EDGES: [(Vec3, Vec3, Vec3); 9] = [
    // On a face, along it: the ray leaves through another face.
    (Vec3::new(4.0, 1.0, 0.0), Vec3::Z, Vec3::new(4.0, 1.0, 3.0)),
    (Vec3::new(0.0, 3.0, 0.0), Vec3::X, Vec3::new(4.0, 3.0, 0.0)),
    (Vec3::new(1.0, 1.0, 3.0), Vec3::Y, Vec3::new(1.0, 3.0, 3.0)),
    // On a face, nearly along it: leaving it at a grazing angle, the ray leaves there; going in,
    // it leaves through another face.
    (
        Vec3::new(4.0, 1.0, 0.0),
        Vec3::new(5e-7, 0.0, 1.0),
        Vec3::new(4.0, 1.0, 0.0),
    ),
    (
        Vec3::new(4.0, 1.0, 0.0),
        Vec3::new(-5e-7, 0.0, 1.0),
        Vec3::new(4.0, 1.0, 3.0),
    ),
    // In the fade, beyond a face: from the nearest point of the box.
    (Vec3::new(4.2, 1.0, 0.0), Vec3::Z, Vec3::new(4.0, 1.0, 3.0)),
    (Vec3::new(4.2, 1.0, 0.0), Vec3::X, Vec3::new(4.0, 1.0, 0.0)),
    (
        Vec3::new(4.2, 1.0, 0.0),
        Vec3::new(-1.0, 0.0, 0.0),
        Vec3::new(-4.0, 1.0, 0.0),
    ),
    (
        Vec3::new(0.0, -0.3, 3.2),
        Vec3::new(0.0, 1.0, -1.0),
        Vec3::new(0.0, 3.0, 0.0),
    ),
];

#[test]
fn a_ray_from_a_face_or_the_fade_leaves_where_it_meets_the_box() {
    for (p, d, there) in EDGES {
        let looked = box_projected(p, d.normalized().unwrap(), &ROOM);
        assert!(
            (looked - (there - ROOM.at)).length() < 1e-4,
            "{p:?} {d:?}: {looked:?}"
        );
        assert!(weight(p, &ROOM) > 0.0);
    }
    // A ray that goes nowhere stays where it is.
    assert_eq!(
        box_projected(Vec3::new(5.0, 1.0, 0.0), Vec3::ZERO, &ROOM),
        Vec3::new(4.0, 1.0, 0.0) - ROOM.at
    );
    // Nor does one so short that the way to the wall overflows.
    assert_eq!(
        box_projected(Vec3::new(0.0, 1.0, 0.0), Vec3::new(1e-39, 0.0, 0.0), &ROOM),
        Vec3::new(0.0, 1.0, 0.0) - ROOM.at
    );
}

#[test]
fn a_probe_lights_its_box_and_fades_outside_it() {
    // Inside, and on the floor and the walls.
    assert_eq!(weight(Vec3::new(0.0, 1.5, 0.0), &ROOM), 1.0);
    assert_eq!(weight(Vec3::new(4.0, 1.5, 0.0), &ROOM), 1.0);
    assert_eq!(weight(Vec3::new(0.0, 0.0, 0.0), &ROOM), 1.0);
    assert_eq!(weight(Vec3::new(4.25, 1.5, 0.0), &ROOM), 0.5);
    assert!((weight(Vec3::new(0.0, -0.4, 0.0), &ROOM) - 0.2).abs() < 1e-6);
    assert_eq!(weight(Vec3::new(4.3, -0.4, 0.0), &ROOM), 0.0);
    assert_eq!(weight(Vec3::new(5.0, 1.5, 0.0), &ROOM), 0.0);
    let sharp = Probe { fade: 0.0, ..ROOM };
    assert_eq!(weight(Vec3::new(3.99, 1.5, 0.0), &sharp), 1.0);
    assert_eq!(weight(Vec3::new(4.01, 1.5, 0.0), &sharp), 0.0);
    let room = Probe::room(Vec3::ZERO, Vec3::new(2.0, 4.0, 6.0), 1.0);
    assert_eq!(room.at, Vec3::new(1.0, 2.0, 3.0));
}

fn from_half(h: u16) -> f32 {
    let exponent = i32::from((h >> 10) & 0x1f);
    let mantissa = f32::from(h & 0x3ff);
    let value = if exponent == 0 {
        mantissa * 2f32.powi(-24)
    } else {
        (1.0 + mantissa / 1024.0) * 2f32.powi(exponent - 15)
    };
    if h & 0x8000 == 0 { value } else { -value }
}

#[test]
fn half_floats_go_there_and_back() {
    for x in [0.0, 0.5, 1.0, 0.13, 3.75, 100.0, 60_000.0] {
        let back = from_half(half(x));
        assert!((back - x).abs() <= x * 1e-3, "{x} {back}");
    }
    assert_eq!(half(-2.0), 0xc000);
    // Too small, too large and not a number.
    assert_eq!((half(1e-9), half(1e9), half(f32::NAN)), (0, 0x7bff, 0));
}

/// A graphics card, or one that draws nothing and only checks the calls.
fn gpu() -> (Gpu, bool) {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => (gpu, true),
        Err(e) => {
            use std::io::Write;
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED the numbers of the light around: {e}"
            );
            (Gpu::noop(), false)
        }
    }
}

fn fill(gpu: &Gpu, cube: &Cube, light: impl Fn(Vec3) -> [f32; 3]) {
    cube.paint(gpu, 0, light);
}

/// Each face of a cube, texel by texel, red, green and blue.
type Faces = Vec<Vec<[f32; 3]>>;

/// Each face of `level` of cube `index`, texel by texel. The noop device copies too, so that
/// wgpu checks the copy without a graphics card. It reads back zeros.
fn read(gpu: &Gpu, cube: &Cube, index: u32, level: u32) -> Faces {
    let size = (cube.size() >> level).max(1);
    let padded = (size * 8).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("cube copy"),
        size: u64::from(padded * size) * 6,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: cube.texture(),
            mip_level: level,
            origin: wgpu::Origin3d {
                x: 0,
                y: 0,
                z: index * 6,
            },
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(size),
            },
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 6,
        },
    );
    gpu.queue.submit([encoder.finish()]);
    buffer.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait().unwrap();
    let bytes = buffer.get_mapped_range(..).unwrap();
    unpack(&bytes, size, padded)
}

/// The six faces of `size` texels in `bytes`, half floats in rows of `padded` bytes, as a copy
/// from [`FORMAT`] lays them out. Alpha is left out.
fn unpack(bytes: &[u8], size: u32, padded: u32) -> Faces {
    let (size, padded) = (size as usize, padded as usize);
    let face = padded * size;
    (0..6)
        .map(|f| {
            (0..size)
                .flat_map(|y| {
                    let line = &bytes[f * face + y * padded..][..size * 8];
                    line.chunks(8).map(|t| {
                        let c = |i: usize| from_half(u16::from_le_bytes([t[i], t[i + 1]]));
                        [c(0), c(2), c(4)]
                    })
                })
                .collect()
        })
        .collect()
}

/// The middle of each texel of a face of `size`, its direction and the part of the sphere it
/// covers.
#[allow(clippy::cast_precision_loss)]
fn texels(size: u32) -> Vec<(usize, Vec3, f32)> {
    let mut all = vec![];
    for face in 0..6 {
        for y in 0..size {
            for x in 0..size {
                let uv = [
                    (x as f32 + 0.5) / size as f32,
                    (y as f32 + 0.5) / size as f32,
                ];
                let (s, t) = (uv[0] * 2.0 - 1.0, uv[1] * 2.0 - 1.0);
                let side = 2.0 / size as f32;
                let solid = side * side / (1.0 + s * s + t * t).powf(1.5);
                all.push((face, direction(face, uv), solid));
            }
        }
    }
    all
}

/// What [`Cube::paint`] puts in a cube of `size`, without the rounding to half floats.
fn painted(size: u32, light: impl Fn(Vec3) -> [f32; 3]) -> Faces {
    let mut faces = vec![vec![]; 6];
    for (face, d, _) in texels(size) {
        faces[face].push(light(d));
    }
    faces
}

/// A world with something to blur: a blue sky lighter towards the horizon, a dark ground, a
/// warm bright patch and a stripe.
fn world(d: Vec3) -> [f32; 3] {
    let up = d.y.max(0.0);
    let toward = d.dot(Vec3::new(0.5, 0.6, 0.62).normalized().unwrap());
    let patch = 6.0 * ((toward - 0.9) / 0.07).clamp(0.0, 1.0);
    let stripe = if d.x.abs() < 0.1 { 0.8 } else { 0.0 };
    [
        0.15 + 0.3 * up + patch + stripe,
        0.2 + 0.4 * up + 0.7 * patch,
        0.1 + 0.8 * up + 0.3 * patch + stripe,
    ]
}

/// The light around `n` weighed by the GGX lobe of `roughness` with n = v, as the prefilter
/// means it, summed over every texel of `source` instead of sampled.
fn lobe(source: &Faces, texels: &[(usize, Vec3, f32)], n: Vec3, roughness: f32) -> [f64; 3] {
    let a = brdf::alpha(roughness);
    let size = source[0].len();
    let (mut sum, mut total) = ([0.0_f64; 3], 0.0_f64);
    for (i, (face, l, solid)) in texels.iter().enumerate() {
        let nl = n.dot(*l);
        if nl <= 0.0 {
            continue;
        }
        let h = (n + *l).normalized().unwrap_or(n);
        let w = f64::from(nl * brdf::distribution(a, n.dot(h)) * solid);
        let light = source[*face][i % size];
        for c in 0..3 {
            sum[c] += w * f64::from(light[c]);
        }
        total += w;
    }
    sum.map(|s| s / total)
}

/// The light around `n` weighed by the cosine, over π: what a white matt surface gives back.
fn cosine(source: &Faces, texels: &[(usize, Vec3, f32)], n: Vec3) -> [f64; 3] {
    let size = source[0].len();
    let mut sum = [0.0_f64; 3];
    for (i, (face, l, solid)) in texels.iter().enumerate() {
        let w = f64::from(n.dot(*l).max(0.0) * solid);
        let light = source[*face][i % size];
        for c in 0..3 {
            sum[c] += w * f64::from(light[c]);
        }
    }
    sum.map(|s| s / std::f64::consts::PI)
}

/// The roughness that level `level` of a probe is prefiltered for.
#[allow(clippy::cast_precision_loss)]
fn roughness_of(level: u32) -> f32 {
    level as f32 / (LEVELS - 1) as f32
}

/// The worst error of `got` against `expected`, relative, from red to blue. Below `floor`, an
/// error counts as if `expected` were `floor`.
fn relative(got: [f32; 3], expected: [f64; 3], floor: f64) -> f64 {
    (0..3)
        .map(|c| (f64::from(got[c]) - expected[c]).abs() / expected[c].max(floor))
        .fold(0.0, f64::max)
}

/// How far `made`, the levels prefiltered from `given`, are from the integral of their lobes,
/// on about a hundred texels of each level: on average, and at worst with its level and face.
/// Level 0 is `given` itself.
#[allow(clippy::cast_precision_loss)]
fn prefilter_errors(given: &Faces, made: &[Faces]) -> (f64, (f64, u32, usize)) {
    let size = given[0].len().isqrt() as u32;
    let all = texels(size);
    let mut errors = vec![];
    for (level, made) in (0..).zip(made) {
        let size = size >> level;
        let texels_per_face = (size * size) as usize;
        let step = (6 * size * size / 100).max(1);
        for (i, (face, n, _)) in texels(size).iter().enumerate().step_by(step as usize) {
            let got = made[*face][i % texels_per_face];
            let expected = if level == 0 {
                given[*face][i % texels_per_face].map(f64::from)
            } else {
                lobe(given, &all, *n, roughness_of(level))
            };
            errors.push((relative(got, expected, 0.05), level, *face));
        }
    }
    let mean = errors.iter().map(|e| e.0).sum::<f64>() / errors.len() as f64;
    let worst = errors
        .iter()
        .copied()
        .fold((0.0, 0, 0), |a, b| if b.0 > a.0 { b } else { a });
    (mean, worst)
}

/// How far `made`, the light a white matt surface gives back from `given`, is from the integral
/// of the cosine at worst.
fn matt_error(given: &Faces, made: &Faces) -> f64 {
    let all = texels(given[0].len().isqrt() as u32);
    let size = made[0].len().isqrt() as u32;
    texels(size)
        .iter()
        .enumerate()
        .map(|(i, (face, n, _))| {
            relative(made[*face][i % made[0].len()], cosine(given, &all, *n), 0.0)
        })
        .fold(0.0, f64::max)
}

/// How far the darkest or brightest colour of `faces` is from white.
fn farthest_from_white<'a>(faces: impl IntoIterator<Item = &'a Faces>) -> f32 {
    faces
        .into_iter()
        .flatten()
        .flatten()
        .flatten()
        .fold(0.0, |w, c| w.max((c - 1.0).abs()))
}

/// Whether `faces` show a sky: blue straight up and lighter at the horizon, and a dark ground
/// straight down that isn't blue.
fn a_sky(faces: &Faces) -> Result<(), String> {
    let size = faces[0].len().isqrt();
    let up = faces[2][size / 2 * size + size / 2];
    let down = faces[3][size / 2 * size + size / 2];
    let side = faces[4][(size / 2 - 1) * size + size / 2];
    if !(up[2] > up[0] * 2.0 && up[2] < side[2]) {
        return Err(format!("not a sky: {up:?} {side:?}"));
    }
    if !(down[0] > down[2] && down[0] < 0.2) {
        return Err(format!("not a ground: {down:?}"));
    }
    Ok(())
}

/// The prefiltered levels are the integral of the lobe of their roughness over every texel of
/// the world, within 1.5% on average and 5% at worst, and what a matt surface gives back within
/// 2%. They sample 256 and 1024 directions of the smaller levels instead: an error of 1% on
/// average and 4% at worst. With the larger levels of Křivánek and Colbert, 6% and 33%.
#[test]
fn the_prefiltered_levels_are_the_integral_of_their_lobes() {
    let (gpu, draws) = gpu();
    let filter = Filter::new(&gpu);
    let source = Cube::new(&gpu, 64, 7, 1);
    let target = Cube::new(&gpu, 64, LEVELS, 2);
    let irradiance = Cube::new(&gpu, IRRADIANCE_SIZE, 1, 2);
    assert_eq!(
        (source.levels(), target.levels(), target.count()),
        (7, LEVELS, 2)
    );
    fill(&gpu, &source, world);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    filter.downsample(&gpu, &mut encoder, &source);
    // Into the second cube, so the first stays as it was.
    filter.specular(&gpu, &mut encoder, &source, &target, 1);
    filter.irradiance(&gpu, &mut encoder, &source, &irradiance, 1);
    gpu.queue.submit([encoder.finish()]);
    let given = read(&gpu, &source, 0, 0);
    let made: Vec<Faces> = (0..LEVELS).map(|l| read(&gpu, &target, 1, l)).collect();
    let matt = read(&gpu, &irradiance, 1, 0);
    if !draws {
        return;
    }
    let (mean, worst) = prefilter_errors(&given, &made);
    assert!(mean < 0.015, "on average {mean}");
    assert!(worst.0 < 0.05, "at worst {worst:?}");
    let worst = matt_error(&given, &matt);
    assert!(worst < 0.02, "matt: {worst}");
}

/// The levels of the integral itself pass the test above, and a level 10% too bright or blurred
/// for another roughness fails it, at that level.
#[test]
fn the_check_of_the_prefilter_catches_a_wrong_level() {
    let given = painted(32, world);
    let all = texels(32);
    let level = |level: u32, roughness: f32| -> Faces {
        let mut faces = vec![vec![]; 6];
        for (face, n, _) in texels(32 >> level) {
            faces[face].push(lobe(&given, &all, n, roughness).map(|c| c as f32));
        }
        faces
    };
    let mut made: Vec<Faces> = (0..LEVELS).map(|l| level(l, roughness_of(l))).collect();
    made[0].clone_from(&given);
    let (mean, worst) = prefilter_errors(&given, &made);
    assert!(mean < 1e-6 && worst.0 < 1e-6, "{mean} {worst:?}");

    let mut bright = made.clone();
    for c in bright[3].iter_mut().flatten().flatten() {
        *c *= 1.1;
    }
    let (mean, worst) = prefilter_errors(&given, &bright);
    assert!(
        mean > 0.01 && (worst.0 - 0.1).abs() < 1e-3,
        "{mean} {worst:?}"
    );
    assert_eq!(worst.1, 3);

    let mut blurred = made;
    blurred[1] = level(1, roughness_of(4));
    let (_, worst) = prefilter_errors(&given, &blurred);
    assert!(worst.0 > 0.05 && worst.1 == 1, "{worst:?}");
}

/// The texels of a cube cover the sphere, a white world is white under every lobe, and the
/// cosine of a white world over π is one: the references above weigh as they should.
#[test]
fn the_references_of_the_filters_weigh_a_white_world_as_white() {
    let all = texels(32);
    let sphere: f32 = all.iter().map(|t| t.2).sum();
    // The middle of each texel stands for all of it: within 0.1%.
    assert!(
        (sphere / (4.0 * std::f32::consts::PI) - 1.0).abs() < 1e-3,
        "{sphere}"
    );
    let white = painted(32, |_| [1.0; 3]);
    for n in [
        Vec3::Y,
        -Vec3::X,
        Vec3::new(0.3, -0.5, 0.8).normalized().unwrap(),
    ] {
        for roughness in [0.2, 0.6, 1.0] {
            let given = lobe(&white, &all, n, roughness);
            assert!(given.iter().all(|c| (c - 1.0).abs() < 1e-9), "{given:?}");
        }
        let matt = cosine(&white, &all, n);
        assert!(matt.iter().all(|c| (c - 1.0).abs() < 1e-3), "{matt:?}");
    }
    // A matt surface facing the warm patch sees more red than one facing the ground.
    let world = painted(32, world);
    let (toward, down) = (
        cosine(
            &world,
            &all,
            Vec3::new(0.5, 0.6, 0.62).normalized().unwrap(),
        ),
        cosine(&world, &all, -Vec3::Y),
    );
    assert!(toward[0] > 2.0 * down[0], "{toward:?} {down:?}");
    // What a matt surface gives back of the white world is white, and 10% more is caught.
    let matt = painted(IRRADIANCE_SIZE, |_| [1.0; 3]);
    assert!(matt_error(&white, &matt) < 1e-3);
    let brighter = painted(IRRADIANCE_SIZE, |_| [1.1; 3]);
    assert!((matt_error(&white, &brighter) - 0.1).abs() < 2e-3);
}

/// Half floats in padded rows, as a copy lays them out, come back as they were painted.
#[test]
fn a_copied_cube_unpacks_to_its_texels() {
    let size = 4_u32;
    let padded = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let faces = painted(size, |d| [d.x + 2.0, d.y * 0.5, 3.0]);
    let mut bytes = vec![0xff_u8; (padded * size * 6) as usize];
    for (f, face) in faces.iter().enumerate() {
        for (i, texel) in face.iter().enumerate() {
            let (y, x) = (i / size as usize, i % size as usize);
            let at = (f * size as usize + y) * padded as usize + x * 8;
            for (c, value) in texel.iter().chain([&1.0]).enumerate() {
                bytes[at + c * 2..][..2].copy_from_slice(&half(*value).to_le_bytes());
            }
        }
    }
    let back = unpack(&bytes, size, padded);
    assert_eq!(back.len(), 6);
    for (got, sent) in back.iter().flatten().zip(faces.iter().flatten()) {
        for c in 0..3 {
            assert!(
                (got[c] - sent[c]).abs() <= sent[c].abs() * 1e-3,
                "{got:?} {sent:?}"
            );
        }
    }
}

/// A white world stays white through every level and for a matt surface: the filters neither
/// make nor lose light.
#[test]
fn a_white_world_stays_white_through_the_filters() {
    let (gpu, draws) = gpu();
    let filter = Filter::new(&gpu);
    let source = Cube::new(&gpu, PROBE_SIZE, LEVELS, 1);
    let target = Cube::new(&gpu, PROBE_SIZE, LEVELS, 1);
    let irradiance = Cube::new(&gpu, IRRADIANCE_SIZE, 1, 1);
    fill(&gpu, &source, |_| [1.0; 3]);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    filter.downsample(&gpu, &mut encoder, &source);
    filter.specular(&gpu, &mut encoder, &source, &target, 0);
    filter.irradiance(&gpu, &mut encoder, &source, &irradiance, 0);
    gpu.queue.submit([encoder.finish()]);
    let mut made: Vec<Faces> = (0..LEVELS).map(|l| read(&gpu, &target, 0, l)).collect();
    made.push(read(&gpu, &irradiance, 0, 0));
    if !draws {
        return;
    }
    let worst = farthest_from_white(&made);
    assert!(worst < 2e-3, "{worst}");
}

#[test]
fn the_farthest_from_white_is_found_on_any_face() {
    let white = painted(4, |_| [1.0; 3]);
    assert_eq!(farthest_from_white([&white, &white]), 0.0);
    let mut dark = white.clone();
    dark[5][3] = [1.0, 0.99, 1.0];
    let mut bright = white.clone();
    bright[0][0][2] = 1.5;
    assert!((farthest_from_white([&white, &dark]) - 0.01).abs() < 1e-6);
    assert_eq!(farthest_from_white([&dark, &bright]), 0.5);
}

/// The sky made in code: blue above, lighter at the horizon, the ground below.
#[test]
fn the_sky_is_blue_above_and_the_ground_below() {
    let (gpu, draws) = gpu();
    let filter = Filter::new(&gpu);
    let sky = Cube::new(&gpu, 16, 1, 1);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    filter.sky(&mut encoder, &sky, 0);
    gpu.queue.submit([encoder.finish()]);
    let faces = read(&gpu, &sky, 0, 0);
    if !draws {
        return;
    }
    a_sky(&faces).unwrap();
}

/// The check above takes a sky for one, and neither a white world nor a sky over a bright or a
/// blue ground.
#[test]
fn the_check_of_the_sky_wants_blue_above_and_dark_below() {
    let sky = |ground: [f32; 3]| {
        move |d: Vec3| {
            if d.y < 0.0 {
                ground
            } else {
                let blue = 0.5 + 0.5 * (1.0 - d.y);
                [0.1, 0.2, blue]
            }
        }
    };
    a_sky(&painted(16, sky([0.1, 0.08, 0.05]))).unwrap();
    assert!(
        a_sky(&painted(16, |_| [1.0; 3]))
            .unwrap_err()
            .starts_with("not a sky")
    );
    let bright = a_sky(&painted(16, sky([0.5, 0.4, 0.3]))).unwrap_err();
    let blue = a_sky(&painted(16, sky([0.05, 0.05, 0.1]))).unwrap_err();
    assert!(bright.starts_with("not a ground") && blue.starts_with("not a ground"));
    // Straight up as blue as at the horizon.
    assert!(a_sky(&painted(16, |_| [0.1, 0.2, 0.9])).is_err());
}

/// One case for the shader: a surface and the light around it, and a probe and a ray.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Case {
    color: [f32; 3],
    roughness: f32,
    specular: [f32; 3],
    metalness: f32,
    irradiance: [f32; 3],
    nv: f32,
    p: [f32; 3],
    fade: f32,
    direction: [f32; 3],
    padding: f32,
    low: [f32; 3],
    more: f32,
    high: [f32; 3],
    most: f32,
    at: [f32; 3],
    last: f32,
}

const CASES: &str = "
struct Case {
    color: vec3f,
    roughness: f32,
    specular: vec3f,
    metalness: f32,
    irradiance: vec3f,
    nv: f32,
    p: vec3f,
    fade: f32,
    direction: vec3f,
    low: vec3f,
    high: vec3f,
    at: vec3f,
}
@group(0) @binding(0) var<storage, read> cases: array<Case>;
@group(0) @binding(1) var<storage, read_write> results: array<vec4f>;

@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3u) {
    let i = id.x;
    if i >= arrayLength(&cases) {
        return;
    }
    let c = cases[i];
    let s = Surface(vec3f(0.0, 1.0, 0.0), c.color, c.roughness, c.metalness);
    let w = probe_weight(c.p, c.low, c.high, c.fade);
    results[2u * i] = vec4f(around_light(s, c.nv, c.specular, c.irradiance), w);
    results[2u * i + 1u] = vec4f(box_projected(c.p, c.direction, c.low, c.high, c.at), 0.0);
}
";

/// `ibl.wgsl` computes what these tests measure: the light a surface gives back, where a probe
/// is looked up and how much it weighs, on the graphics card and here.
#[test]
fn the_shader_gives_the_same_numbers() {
    let (gpu, draws) = gpu();
    let v = |v: Vec3| [v.x, v.y, v.z];
    let mut cases = vec![];
    let mut expected = vec![];
    for (i, roughness) in (0u8..).zip(ROUGHNESS) {
        for metalness in [0.0, 0.4, 1.0] {
            for (j, nv) in (0u8..).zip(VIEWS) {
                let turn = f32::from(i * 5 + j);
                let s = Surface {
                    color: [0.9, 0.6, 0.2],
                    ..white(roughness, metalness)
                };
                let (specular, irradiance) = ([1.5, 0.7, 0.2], [0.3, 0.4, 0.6]);
                let p = Vec3::new(turn.sin() * 3.0, 1.0 + 0.1 * turn, turn.cos() * 2.0);
                let direction = Vec3::new(turn.cos(), (turn * 0.7).sin(), -0.5)
                    .normalized()
                    .unwrap();
                let light = around_light(&s, nv, specular, irradiance);
                expected.push([light[0], light[1], light[2], weight(p, &ROOM)]);
                let looked = box_projected(p, direction, &ROOM);
                expected.push([looked.x, looked.y, looked.z, 0.0]);
                cases.push(Case {
                    color: s.color,
                    roughness,
                    specular,
                    metalness,
                    irradiance,
                    nv,
                    p: v(p),
                    fade: ROOM.fade,
                    direction: v(direction),
                    padding: 0.0,
                    low: v(ROOM.low),
                    more: 0.0,
                    high: v(ROOM.high),
                    most: 0.0,
                    at: v(ROOM.at),
                    last: 0.0,
                });
            }
        }
    }
    // The faces of the box and its fade.
    for (p, direction, _) in EDGES {
        let direction = direction.normalized().unwrap();
        let s = white(0.5, 0.0);
        let light = around_light(&s, 0.5, [1.0; 3], [1.0; 3]);
        expected.push([light[0], light[1], light[2], weight(p, &ROOM)]);
        let looked = box_projected(p, direction, &ROOM);
        expected.push([looked.x, looked.y, looked.z, 0.0]);
        cases.push(Case {
            color: s.color,
            roughness: s.roughness,
            specular: [1.0; 3],
            metalness: s.metalness,
            irradiance: [1.0; 3],
            nv: 0.5,
            p: v(p),
            fade: ROOM.fade,
            direction: v(direction),
            padding: 0.0,
            low: v(ROOM.low),
            more: 0.0,
            high: v(ROOM.high),
            most: 0.0,
            at: v(ROOM.at),
            last: 0.0,
        });
    }
    let source =
        brdf::wgsl(0, 2) + include_str!("../brdf.wgsl") + include_str!("../ibl.wgsl") + CASES;
    let got = compute(&gpu, &source, bytemuck::cast_slice(&cases), expected.len());
    if !draws {
        return;
    }
    if let Some(wrong) = mismatch(&got, &expected) {
        panic!("{wrong}");
    }
}

/// The first number of `got` that is more than 0.1% from `expected`, relative to it or to 1,
/// whichever is larger. Too few or too many numbers are wrong too.
fn mismatch(got: &[[f32; 4]], expected: &[[f32; 4]]) -> Option<String> {
    if got.len() != expected.len() {
        return Some(format!("{} results, not {}", got.len(), expected.len()));
    }
    for (i, (got, expected)) in got.iter().zip(expected).enumerate() {
        for c in 0..4 {
            let error = (got[c] - expected[c]).abs() / expected[c].abs().max(1.0);
            if error.is_nan() || error >= 1e-3 {
                return Some(format!("case {i}, {c}: {got:?} {expected:?}"));
            }
        }
    }
    None
}

#[test]
fn the_comparison_with_the_shader_finds_the_first_wrong_number() {
    let expected = [[0.5, 2.0, -40.0, 1.0], [0.0, 0.25, 1.0, 0.0]];
    assert_eq!(mismatch(&expected, &expected), None);
    // Within 0.1% of 1 below 1, and of the number above it.
    let close = [[0.5009, 2.0018, -40.03, 1.0], [0.0009, 0.25, 1.0, 0.0]];
    assert_eq!(mismatch(&close, &expected), None);
    let far = [[0.5, 2.0, -40.1, 1.0], [0.0, 0.25, 1.0, 0.002]];
    assert!(mismatch(&far, &expected).unwrap().starts_with("case 0, 2"));
    let nan = [[0.5, 2.0, -40.0, 1.0], [0.0, f32::NAN, 1.0, 0.0]];
    assert!(mismatch(&nan, &expected).unwrap().starts_with("case 1, 1"));
    assert_eq!(
        mismatch(&expected[..1], &expected).unwrap(),
        "1 results, not 2"
    );
}

/// Runs `main` of `source` on `input`, which gives `count` results of four numbers.
fn compute(gpu: &Gpu, source: &str, input: &[u8], count: usize) -> Vec<[f32; 4]> {
    let device = &gpu.device;
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("ibl cases"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("ibl cases"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let input = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("cases"),
        contents: input,
        usage: wgpu::BufferUsages::STORAGE,
    });
    let size = (count * 16) as u64;
    let output = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("results"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("read"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let tables = brdf::tables(device);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: input.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: tables.as_entire_binding(),
            },
        ],
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        let groups = u32::try_from(count / 2).unwrap().div_ceil(64);
        pass.dispatch_workgroups(groups, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &read, 0, size);
    gpu.queue.submit([encoder.finish()]);
    read.map_async(wgpu::MapMode::Read, .., |_| ());
    gpu.wait().unwrap();
    let bytes = read.get_mapped_range(..).unwrap();
    bytemuck::cast_slice(&bytes).to_vec()
}

/// Also on a machine without a graphics card, where nothing else reads it.
#[test]
fn the_filter_shader_is_valid() {
    let source = shader();
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::empty())
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
}
