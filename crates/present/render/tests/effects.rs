//! The built-in stages, each with a number that it changes and that stays without it. A machine
//! without a graphics card skips these, and says so.

use kepler_math::Vec3;
use kepler_render::post::{COLOR, Camera, Chain, DEPTH, NORMALS, Pass, Passes, Stages};
use kepler_render::{Gpu, View};
use std::io::Write;

type Image = Vec<[f32; 4]>;

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

const VIEW: View = View {
    eye: Vec3::new(0.0, 4.0, 6.0),
    target: Vec3::ZERO,
    angle: 1.0,
    to_sun: Vec3::Y,
    shadows: 10.0,
    sight: 100.0,
};

fn image(size: [u32; 2], pixel: impl Fn(usize, usize) -> [f32; 4]) -> Image {
    let [w, h] = size.map(|s| s as usize);
    (0..w * h).map(|i| pixel(i % w, i / w)).collect()
}

fn passes(config: &str) -> Passes {
    Stages::built_in()
        .pipeline(config)
        .unwrap_or_else(|e| panic!("{e}"))
}

/// Runs `passes` `frames` times on one view and gives the scene's colour after them.
fn run(
    gpu: &Gpu,
    passes: &Passes,
    size: [u32; 2],
    view: &View,
    inputs: &[(&str, Image)],
    frames: usize,
) -> Image {
    let mut chain = Chain::new(gpu, passes).unwrap_or_else(|e| panic!("{e}"));
    chain.prepare(gpu, size, 1);
    #[allow(clippy::cast_precision_loss)]
    let camera = Camera::of(view, size[0] as f32 / size[1] as f32);
    for _ in 0..frames {
        for (name, pixels) in inputs {
            chain.write(gpu, 0, name, pixels);
        }
        let mut encoder = gpu.device().create_command_encoder(&Default::default());
        chain.run(gpu, &mut encoder, &[camera]);
        gpu.queue().submit([encoder.finish()]);
    }
    chain.read(gpu, 0, COLOR, 0).unwrap()
}

#[test]
fn bloom_spreads_light_around_a_bright_pixel_and_leaves_dim_light() {
    let Some(gpu) = gpu() else { return };
    let size = [128, 64];
    let scene = image(size, |x, y| {
        // A small bright thing, such as a fireball far away.
        let v = if (62..66).contains(&x) && (30..34).contains(&y) {
            20.0
        } else {
            0.4
        };
        [v, v * 0.5, 0.1, 1.0]
    });
    let bloom = passes("[[stage]]\nuse = \"bloom\"\n");
    let out = run(&gpu, &bloom, size, &VIEW, &[(COLOR, scene.clone())], 1);
    let at = |img: &Image, x: usize, y: usize| img[y * 128 + x][0];
    for (x, y) in [(68, 32), (64, 27), (70, 36), (56, 32)] {
        let gained = at(&out, x, y) - at(&scene, x, y);
        assert!(gained > 0.005, "light around at {x} {y}: {gained}");
    }
    // Moderate: the glow next to the spot is far dimmer than the spot.
    assert!(at(&out, 67, 32) - 0.4 < 2.0, "{}", at(&out, 67, 32));
    // Light below the threshold gains nothing, far from the spot.
    assert!((at(&out, 5, 5) - 0.4).abs() < 1e-3, "{}", at(&out, 5, 5));
    let total = |img: &Image| img.iter().map(|p| p[0]).sum::<f32>();
    assert!(total(&out) > total(&scene));
}

/// Shows in red whether each value of the glow is a number below 65000, the largest 16-bit number
/// being 65504. A software GPU writes 65504 in place of infinity, so finite isn't enough.
const SHOW_GLOW: &str = "
@fragment
fn show(in: Varying) -> @location(0) vec4f {
    let c = nearest(glow, in.uv, vec2i(0)).rgb;
    let finite = all(c == c) && all(abs(c) < vec3f(65000.0));
    return vec4f(select(0.0, 1.0, finite), 0.0, 0.0, 1.0);
}
";

#[test]
fn bloom_of_a_large_region_as_bright_as_the_scene_gives_stays_a_finite_number() {
    let Some(gpu) = gpu() else { return };
    let size = [64, 64];
    // The most that the scene gives post effects, over most of the picture.
    let scene = image(size, |x, y| {
        let v = if (8..56).contains(&x) && (8..56).contains(&y) {
            32768.0
        } else {
            0.4
        };
        [v, v, v, 1.0]
    });
    let mut bloom = passes("[[stage]]\nuse = \"bloom\"\n");
    bloom.pass(Pass::new("show", SHOW_GLOW, "show", COLOR).read("glow", "bloom_glow"));
    let out = run(&gpu, &bloom, size, &VIEW, &[(COLOR, scene)], 1);
    let broken = out.iter().filter(|p| p[0] != 1.0).count();
    assert_eq!(broken, 0, "pixels of the glow past 16 bits");
}

#[test]
fn tone_mapping_keeps_every_value_in_range_and_in_order() {
    let Some(gpu) = gpu() else { return };
    let size = [16, 1];
    // From dark to 64 times brighter than white.
    let ramp = image(size, |x, _| {
        let v =
            0.05 * 2f32.powi(i32::try_from(x).unwrap() / 2) * if x % 2 == 0 { 1.0 } else { 1.4 };
        [v, v, v, 1.0]
    });
    let mapped = run(
        &gpu,
        &passes("[[stage]]\nuse = \"tone_map\"\n"),
        size,
        &VIEW,
        &[(COLOR, ramp.clone())],
        1,
    );
    assert!(
        mapped.iter().flatten().all(|v| (0.0..=1.0).contains(v)),
        "{mapped:?}"
    );
    for pair in mapped.windows(2) {
        assert!(pair[1][0] > pair[0][0], "in order: {pair:?}");
    }
    // Without it, everything above 1 would be the same white.
    let above: Vec<f32> = mapped
        .iter()
        .zip(&ramp)
        .filter(|(_, r)| r[0] > 1.0)
        .map(|(m, _)| m[0])
        .collect();
    assert!(
        above.len() >= 5 && above.iter().all(|v| *v < 0.999),
        "{above:?}"
    );
    // Dark stays dark, and the middle grey of a scene stays in the middle.
    assert!(mapped[0][0] < 0.05, "{}", mapped[0][0]);
    let grey = run(
        &gpu,
        &passes("[[stage]]\nuse = \"tone_map\"\n"),
        [1, 1],
        &VIEW,
        &[(COLOR, vec![[0.18, 0.18, 0.18, 1.0]])],
        1,
    );
    assert!((0.1..0.3).contains(&grey[0][0]), "{}", grey[0][0]);
}

/// How much of the pixel at `x`, `y` lies below the edge `y = 10.5 + (x - 0.5) / 8`.
#[allow(clippy::cast_precision_loss)]
fn covered(x: usize, y: usize) -> f32 {
    let n = 64;
    (0..n)
        .map(|i| {
            let u = x as f32 + (i as f32 + 0.5) / n as f32;
            let edge = 10.5 + (u - 0.5) / 8.0;
            (y as f32 + 1.0 - edge).clamp(0.0, 1.0)
        })
        .sum::<f32>()
        / n as f32
}

/// How far the pixels along the edge are from what the edge covers of them: the steps of an edge
/// that isn't smooth.
fn steps(img: &Image, width: usize) -> f32 {
    let mut error = 0.0;
    for (i, p) in img.iter().enumerate() {
        let (x, y) = (i % width, i / width);
        if (9..=18).contains(&y) {
            error += (p[0] - (0.1 + 0.8 * covered(x, y))).abs();
        }
    }
    error
}

#[test]
fn fxaa_smooths_the_steps_of_an_edge_and_leaves_flat_light() {
    let Some(gpu) = gpu() else { return };
    let size = [64, 32];
    // A nearly flat edge, one pixel up every 8, without any smoothing.
    let edge = image(size, |x, y| {
        #[allow(clippy::cast_precision_loss)]
        let below = y as f32 > 10.0 + x as f32 / 8.0;
        let v = if below { 0.9 } else { 0.1 };
        [v, v, v, 1.0]
    });
    let fxaa = passes("[[stage]]\nuse = \"fxaa\"\n");
    let out = run(&gpu, &fxaa, size, &VIEW, &[(COLOR, edge.clone())], 1);
    let (before, after) = (steps(&edge, 64), steps(&out, 64));
    assert!(after < before * 0.7, "fewer steps: {before} {after}");
    // Some pixels between the two colours, where there were none.
    let between = out.iter().filter(|p| p[0] > 0.2 && p[0] < 0.8).count();
    assert!(between > 20, "{between}");
    // Far from the edge, nothing changes.
    for (x, y) in [(5, 2), (60, 30), (30, 25)] {
        assert!((out[y * 64 + x][0] - edge[y * 64 + x][0]).abs() < 1e-3);
    }
}

/// A floor at y = 0 and a wall at x = 0, which meet in a corner, seen from the side of the floor.
struct Corner {
    view: View,
    size: [u32; 2],
}

impl Corner {
    /// Where the ray of each pixel meets the floor or the wall first, and its normal.
    fn hit(&self, x: usize, y: usize) -> Option<(Vec3, Vec3)> {
        #[allow(clippy::cast_precision_loss)]
        let [w, h] = self.size.map(|s| s as f32);
        #[allow(clippy::cast_precision_loss)]
        let (nx, ny) = (
            (x as f32 + 0.5) / w * 2.0 - 1.0,
            1.0 - (y as f32 + 0.5) / h * 2.0,
        );
        let ray = self.view.ray(w / h, nx, ny);
        let eye = self.view.eye;
        let floor = (ray.y < 0.0).then(|| -eye.y / ray.y);
        let wall = (ray.x < 0.0).then(|| -eye.x / ray.x);
        let (t, normal) = match (floor, wall) {
            (Some(f), Some(w)) if w < f => (w, Vec3::X),
            (Some(f), _) => (f, Vec3::Y),
            (None, Some(w)) => (w, Vec3::X),
            (None, None) => return None,
        };
        // Points on the wall below the floor or on the floor behind the wall aren't there.
        let p = eye + ray * t;
        (p.x >= -1e-4 && p.y >= -1e-4).then_some((p, normal))
    }

    /// The depth buffer and the normals of the scene.
    fn inputs(&self) -> (Image, Image) {
        buffers(&self.view, self.size, |x, y| self.hit(x, y))
    }
}

/// How much of the sky a point sees, cosine-weighted, if what is closer than `radius` hides it:
/// rays on the CPU against the floor and the wall.
fn traced(p: Vec3, n: Vec3, radius: f32) -> f32 {
    // A frame around the normal.
    let t = if n.y.abs() > 0.5 { Vec3::X } else { Vec3::Y };
    let b = n.cross(t).normalized().unwrap();
    let t = b.cross(n);
    let (rings, turns) = (48, 96);
    let mut seen = 0.0;
    let mut all = 0.0;
    for i in 0..rings {
        for j in 0..turns {
            // Equal areas of the disc below the hemisphere: a cosine-weighted grid.
            #[allow(clippy::cast_precision_loss)]
            let (u, v) = (
                (i as f32 + 0.5) / rings as f32,
                (j as f32 + 0.5) / turns as f32,
            );
            let r = u.sqrt();
            let phi = v * std::f32::consts::TAU;
            let d = t * (r * phi.cos()) + b * (r * phi.sin()) + n * (1.0 - u).sqrt();
            let start = p + n * 1e-3;
            let hits = [(start.y, d.y), (start.x, d.x)]
                .iter()
                .any(|&(o, dir)| dir < 0.0 && -o / dir < radius);
            all += 1.0;
            if !hits {
                seen += 1.0;
            }
        }
    }
    seen / all
}

#[test]
fn gtao_matches_rays_in_a_corner() {
    let Some(gpu) = gpu() else { return };
    let corner = Corner {
        view: View {
            eye: Vec3::new(3.0, 2.0, 4.0),
            target: Vec3::new(0.0, 0.3, 0.0),
            ..VIEW
        },
        size: [96, 64],
    };
    let (depth, normals) = corner.inputs();
    let radius = 1.0;
    // Only the occlusion: white light, no bounces, many frames for the history.
    let config = format!("[[stage]]\nuse = \"gtao\"\nradius = {radius}\nalbedo = 0.0\n");
    let white = image(corner.size, |_, _| [1.0; 4]);
    let inputs = [(COLOR, white), (DEPTH, depth), (NORMALS, normals)];
    let out = run(
        &gpu,
        &passes(&config),
        corner.size,
        &corner.view,
        &inputs,
        32,
    );
    // Compare blocks of 8 × 8 pixels, so that what's left of the noise counts little.
    let (mut worst, mut darkest, mut lightest, mut sum) = (0.0_f32, 1.0_f32, 0.0_f32, 0.0);
    let mut compared = 0;
    for by in 0..8 {
        for bx in 0..12 {
            let mut got = 0.0;
            let mut want = 0.0;
            let mut count = 0.0;
            for y in by * 8..by * 8 + 8 {
                for x in bx * 8..bx * 8 + 8 {
                    let Some((p, n)) = corner.hit(x, y) else {
                        continue;
                    };
                    // The edge of what's on the picture has no neighbours on one side.
                    if x < 4 || y < 4 || x > 91 || y > 59 {
                        continue;
                    }
                    got += out[y * 96 + x][0];
                    want += traced(p, n, radius);
                    count += 1.0;
                }
            }
            if count < 32.0 {
                continue;
            }
            let (got, want) = (got / count, want / count);
            worst = worst.max((got - want).abs());
            sum += (got - want).abs();
            darkest = darkest.min(want);
            lightest = lightest.max(want);
            compared += 1;
        }
    }
    // The scene has both: open floor and the corner.
    assert!(
        compared > 40 && darkest < 0.85 && lightest > 0.97,
        "{compared} {darkest} {lightest}"
    );
    // Screen space misses what is off the picture, and its slices are few: on this Mac the
    // blocks differ by 0.033 on average, and by 0.111 at most.
    #[allow(clippy::cast_precision_loss)]
    let mean = sum / compared as f32;
    assert!(
        mean < 0.045 && worst < 0.13,
        "GTAO and rays differ by {mean} on average, {worst} at most"
    );
}

#[test]
fn every_built_in_stage_has_a_budget() {
    let stages = Stages::built_in();
    for name in ["bloom", "tone_map", "fxaa", "gtao"] {
        let budget = stages.budget(name).unwrap();
        assert!(budget > 0.0 && budget <= 2.0, "{name}: {budget}");
    }
}

/// A floor at y = 0 and the top of a table above it, as in the `occlusion` sample.
struct Table {
    view: View,
    size: [u32; 2],
}

const TOP: [Vec3; 2] = [Vec3::new(-1.2, 0.75, -0.6), Vec3::new(1.2, 0.85, 0.6)];

impl Table {
    /// Where the ray through `x`, `y` on the picture, in pixels from the top left, meets the
    /// floor or the table first, and its normal.
    fn hit(&self, x: f32, y: f32) -> Option<(Vec3, Vec3)> {
        #[allow(clippy::cast_precision_loss)]
        let [w, h] = self.size.map(|s| s as f32);
        let ray = self.view.ray(w / h, x / w * 2.0 - 1.0, 1.0 - y / h * 2.0);
        let eye = self.view.eye;
        let mut best: Option<(f32, Vec3)> = (ray.y < 0.0).then(|| (-eye.y / ray.y, Vec3::Y));
        // The box, one pair of planes for each axis.
        let (o, d) = ([eye.x, eye.y, eye.z], [ray.x, ray.y, ray.z]);
        let (lo, hi) = (
            [TOP[0].x, TOP[0].y, TOP[0].z],
            [TOP[1].x, TOP[1].y, TOP[1].z],
        );
        let (mut near, mut far, mut axis) = (0.0_f32, f32::MAX, 0);
        for i in 0..3 {
            if d[i].abs() < 1e-9 {
                if o[i] < lo[i] || o[i] > hi[i] {
                    near = f32::MAX;
                }
                continue;
            }
            let (a, b) = ((lo[i] - o[i]) / d[i], (hi[i] - o[i]) / d[i]);
            let (a, b) = (a.min(b), a.max(b));
            if a > near {
                near = a;
                axis = i;
            }
            far = far.min(b);
        }
        if near <= far && best.is_none_or(|(t, _)| near < t) {
            let mut n = [0.0; 3];
            n[axis] = -d[axis].signum();
            best = Some((near, Vec3::new(n[0], n[1], n[2])));
        }
        best.map(|(t, n)| (eye + ray * t, n))
    }
}

/// The depth buffer and the normals of a scene that `hit` gives for each pixel.
fn buffers(
    view: &View,
    size: [u32; 2],
    hit: impl Fn(usize, usize) -> Option<(Vec3, Vec3)>,
) -> (Image, Image) {
    let (near, far) = (0.1, 1000.0);
    let forward = (view.target - view.eye).normalized().unwrap();
    let mut depth = vec![];
    let mut normals = vec![];
    for y in 0..size[1] as usize {
        for x in 0..size[0] as usize {
            match hit(x, y) {
                Some((p, n)) => {
                    let d = (p - view.eye).dot(forward);
                    depth.push([(far - near * far / d) / (far - near), 0.0, 0.0, 0.0]);
                    normals.push([n.x, n.y, n.z, 1.0]);
                }
                None => {
                    depth.push([1.0, 0.0, 0.0, 0.0]);
                    normals.push([0.0; 4]);
                }
            }
        }
    }
    (depth, normals)
}

/// GTAO as the stage computes it, but with many slices, a step for each pixel, the exact surface
/// at each step instead of a depth buffer, and no noise, blur or history: what the stage should
/// come close to.
fn reference_gtao(table: &Table, x: usize, y: usize, radius: f32) -> Option<f32> {
    use std::f32::consts::PI;
    #[allow(clippy::cast_precision_loss)]
    let [w, h] = table.size.map(|s| s as f32);
    let camera = Camera::of(&table.view, w / h);
    let to_view = |world: Vec3| {
        let d = world - camera.eye;
        Vec3::new(
            d.dot(camera.right),
            d.dot(camera.up),
            -d.dot(camera.forward),
        )
    };
    #[allow(clippy::cast_precision_loss)]
    let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
    let (world, world_normal) = table.hit(fx, fy)?;
    let p = to_view(world);
    let v = (-p).normalized().unwrap();
    let n = Vec3::new(
        world_normal.dot(camera.right),
        world_normal.dot(camera.up),
        -world_normal.dot(camera.forward),
    );
    let reach = radius / (-p.z * camera.ray[1]) * h * 0.5;
    // Each slice jumps where it passes a corner of the table, so many of them, for small jumps.
    let slices = 64;
    let mut seen = 0.0;
    for s in 0..slices {
        #[allow(clippy::cast_precision_loss)]
        let phi = (s as f32 + 0.5) / slices as f32 * PI;
        let omega = (phi.cos(), phi.sin());
        let direction = Vec3::new(omega.0, -omega.1, 0.0);
        let across = (direction - v * direction.dot(v)).normalized().unwrap();
        let axis = direction.cross(v).normalized().unwrap();
        let projected = n - axis * n.dot(axis);
        let length_n = projected.length();
        let cos_n = (projected.dot(v) / length_n.max(1e-4)).clamp(-1.0, 1.0);
        let angle_n = projected.dot(across).signum() * cos_n.acos();
        let mut horizons = [-1.0_f32; 2];
        for (side, way) in [-1.0_f32, 1.0].into_iter().enumerate() {
            // `reach` is the radius at the depth of the point. What is nearer, such as the table,
            // shows the radius larger, so look farther.
            let mut k = 1.0;
            while k <= 1.5 * reach {
                let (sx, sy) = (fx + omega.0 * way * k, fy + omega.1 * way * k);
                k += 1.0;
                if sx < 0.0 || sy < 0.0 || sx > w || sy > h {
                    break;
                }
                let Some((q, _)) = table.hit(sx, sy) else {
                    continue;
                };
                let delta = to_view(q) - p;
                let gap = delta.length();
                let falloff = ((radius - gap) / (0.2 * radius)).clamp(0.0, 1.0);
                let cos_h = -1.0 + (delta.dot(v) / gap.max(1e-4) + 1.0) * falloff;
                horizons[side] = horizons[side].max(cos_h);
            }
        }
        let arc =
            |h: f32| 0.25 * (-(2.0 * h - angle_n).cos() + angle_n.cos() + 2.0 * h * angle_n.sin());
        let h0 = angle_n + (-horizons[0].acos() - angle_n).max(-PI * 0.5);
        let h1 = angle_n + (horizons[1].acos() - angle_n).min(PI * 0.5);
        seen += length_n * (arc(h0) + arc(h1));
    }
    #[allow(clippy::cast_precision_loss)]
    Some((seen / slices as f32).clamp(0.0, 1.0))
}

/// Turns of `values` up and down by more than `least` each: the steps of a line that should be
/// smooth. Noise below `least` doesn't count.
fn turns(values: &[f32], least: f32) -> usize {
    let (mut count, mut way, mut extreme) = (0, 0.0_f32, values[0]);
    let (mut low, mut high) = (values[0], values[0]);
    for &v in &values[1..] {
        if way == 0.0 {
            // Which way it goes first.
            (low, high) = (low.min(v), high.max(v));
            if v - low > least {
                (way, extreme) = (1.0, v);
            } else if high - v > least {
                (way, extreme) = (-1.0, v);
            }
        } else if (v - extreme) * way > 0.0 {
            extreme = v;
        } else if (extreme - v) * way > least {
            count += 1;
            (way, extreme) = (-way, v);
        }
    }
    count
}

#[test]
#[allow(clippy::cast_precision_loss)]
fn gtao_stays_near_a_reference_and_shows_no_steps_as_the_radius_grows() {
    let Some(gpu) = gpu() else { return };
    // The camera and the table of the `occlusion` sample, at the size of its pictures.
    let table = Table {
        view: View {
            eye: Vec3::new(2.2, 3.4, 5.2),
            target: Vec3::new(-1.0, 0.8, -1.5),
            angle: 0.9,
            ..VIEW
        },
        size: [320, 180],
    };
    let [w, h] = table.size.map(|s| s as usize);
    let hit = |x: usize, y: usize| table.hit(x as f32 + 0.5, y as f32 + 0.5);
    let (depth, normals) = buffers(&table.view, table.size, hit);
    let floor = |x: usize, y: usize| hit(x, y).is_some_and(|(p, n)| n.y > 0.5 && p.y < 1e-3);
    // Only the floor, away from the edges of the table on the picture.
    let open = |x: usize, y: usize| {
        (3..w - 3).contains(&x)
            && (3..h - 3).contains(&y)
            && (0..=6).all(|i| floor(x + i - 3, y) && floor(x, y + i - 3))
    };
    // Rows across the streaks under the table, columns across those beside it.
    let mut lines: Vec<Vec<(usize, usize)>> = vec![];
    for y in [70, 100, 125, 135, 150] {
        lines.push((0..w).map(|x| (x, y)).collect());
    }
    for x in [40, 100, 160, 240] {
        lines.push((0..h).map(|y| (x, y)).collect());
    }
    let white = image(table.size, |_, _| [1.0; 4]);
    let inputs = [(COLOR, white), (DEPTH, depth), (NORMALS, normals)];
    let mut report = String::new();
    let mut fine = true;
    // From small to the largest of the sample's dial. Before #496, 0.04 to 0.05 from the reference
    // on average, and 3 to 7 steps for 1000 pixels; after it, under 0.01 and under 2 on lavapipe.
    for radius in [0.5, 1.5, 3.0] {
        let config = format!("[[stage]]\nuse = \"gtao\"\nradius = {radius}\nalbedo = 0.0\n");
        let out = run(&gpu, &passes(&config), table.size, &table.view, &inputs, 32);
        let (mut error, mut pixels, mut steps) = (0.0, 0, 0);
        for line in &lines {
            let want: Vec<Option<f32>> = line
                .iter()
                .map(|&(x, y)| {
                    open(x, y)
                        .then(|| reference_gtao(&table, x, y, radius))
                        .flatten()
                })
                .collect();
            // Runs where the reference is smooth: its second difference is small.
            let mut run: Vec<(f32, f32)> = vec![];
            for i in 0..line.len() {
                let smooth = i > 0
                    && i + 1 < line.len()
                    && match (want[i - 1], want[i], want[i + 1]) {
                        (Some(a), Some(b), Some(c)) => (a - 2.0 * b + c).abs() < 0.004,
                        _ => false,
                    };
                if smooth {
                    let (x, y) = line[i];
                    run.push((want[i].unwrap(), out[y * w + x][0]));
                }
                if !smooth || i + 1 == line.len() {
                    if run.len() >= 8 {
                        let (want, got): (Vec<f32>, Vec<f32>) = run.iter().copied().unzip();
                        error += run.iter().map(|(a, b)| (a - b).abs()).sum::<f32>();
                        pixels += run.len();
                        steps += turns(&got, 0.01).saturating_sub(turns(&want, 0.01));
                    }
                    run.clear();
                }
            }
        }
        assert!(pixels > 1500, "{radius} m: only {pixels} pixels to compare");
        let error = error / pixels as f32;
        let per_thousand = steps as f32 * 1000.0 / pixels as f32;
        report += &format!(
            "{radius} m: {error:.4} from the reference on average, {per_thousand:.2} steps for \
             1000 pixels, of {pixels} pixels\n"
        );
        fine &= error < 0.02 && per_thousand < 3.0;
    }
    assert!(fine, "{report}");
    let _ = writeln!(std::io::stderr(), "{report}");
}
