//! The built-in stages, each with a number that it changes and that stays without it. A machine
//! without a graphics card skips these, and says so.

use kepler_math::Vec3;
use kepler_render::post::{COLOR, Camera, Chain, DEPTH, NORMALS, Passes, Stages};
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
        let (near, far) = (0.1, 1000.0);
        let forward = (self.view.target - self.view.eye).normalized().unwrap();
        let mut depth = vec![];
        let mut normals = vec![];
        for y in 0..self.size[1] as usize {
            for x in 0..self.size[0] as usize {
                match self.hit(x, y) {
                    Some((p, n)) => {
                        let d = (p - self.view.eye).dot(forward);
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
