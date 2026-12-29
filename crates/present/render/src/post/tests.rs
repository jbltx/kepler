//! Each primitive against a reference on the CPU. The tests that draw skip on a machine without a
//! graphics card, and say so. The checks of [`check::plan`] and of the calls to wgpu run anywhere.

use super::chain::{FrameData, f32_from, half_from};
use super::check;
use super::*;
use crate::{Gpu, View};
use kepler_math::Vec3;
use std::io::Write;

const VIEW: View = View {
    eye: Vec3::new(1.0, 6.0, 8.0),
    target: Vec3::ZERO,
    angle: 1.0,
    to_sun: Vec3::Y,
    shadows: 10.0,
    sight: 100.0,
};

/// A device for the tests that draw, and whether it does. Without a graphics card, such as on CI,
/// it is one that draws nothing: wgpu still checks every call and the read back still runs, but
/// the pixels are zero, so [`check!`] doesn't judge them.
struct Device {
    gpu: Gpu,
    draws: bool,
}

impl std::ops::Deref for Device {
    type Target = Gpu;
    fn deref(&self) -> &Gpu {
        &self.gpu
    }
}

fn device() -> Device {
    device_from(pollster::block_on(Gpu::new()))
}

/// Both answers get a test, so that line coverage is the same with a graphics card and without
/// (#490).
fn device_from(opened: Result<Gpu, crate::Error>) -> Device {
    match opened {
        Ok(gpu) => Device { gpu, draws: true },
        Err(e) => {
            let _ = writeln!(
                std::io::stderr(),
                "SKIPPED the pixels of a test that draws, which runs on a device that draws nothing: {e}"
            );
            Device {
                gpu: Gpu::noop(),
                draws: false,
            }
        }
    }
}

/// `assert!` about pixels, which only a device that draws can fail. The condition always runs.
macro_rules! check {
    ($device:expr, $holds:expr $(, $($message:tt)+)?) => {{
        let holds: bool = $holds;
        // Read before `||`, which would skip it where the pixels hold, and leave the line
        // uncovered only on a machine that draws (#490).
        let draws = $device.draws;
        assert!(holds || !draws $(, $($message)+)?);
    }};
}

#[test]
fn a_device_draws_unless_no_graphics_card_opened() {
    assert!(device_from(Ok(Gpu::noop())).draws);
    assert!(!device_from(Err(crate::Error::new("none here".into()))).draws);
}

type Image = Vec<[f32; 4]>;

/// A number from 0 to 1 that changes from pixel to pixel, always the same.
#[allow(clippy::cast_precision_loss)]
fn noise(i: usize, seed: u32) -> f32 {
    let mut x = u32::try_from(i).unwrap().wrapping_mul(2_654_435_761) ^ seed;
    x ^= x >> 15;
    x = x.wrapping_mul(2_246_822_519);
    x ^= x >> 13;
    (x % 10_000) as f32 / 10_000.0
}

fn image(size: [u32; 2], pixel: impl Fn(usize, usize) -> [f32; 4]) -> Image {
    let [w, h] = size.map(|s| s as usize);
    (0..w * h).map(|i| pixel(i % w, i / w)).collect()
}

fn camera(view: &View, [w, h]: [u32; 2]) -> Camera {
    #[allow(clippy::cast_precision_loss)]
    Camera::of(view, w as f32 / h as f32)
}

/// Runs `passes` for `frames` frames on one view, with `inputs` written before each.
fn run(gpu: &Gpu, passes: &Passes, size: [u32; 2], inputs: &[(&str, Image)]) -> Chain {
    let mut chain = Chain::new(gpu, passes).unwrap_or_else(|e| panic!("{e}"));
    chain.prepare(gpu, size, 1);
    frame(gpu, &mut chain, &[camera(&VIEW, size)], inputs);
    chain
}

fn frame(gpu: &Gpu, chain: &mut Chain, cameras: &[Camera], inputs: &[(&str, Image)]) {
    for (name, pixels) in inputs {
        for view in 0..cameras.len() {
            chain.write(gpu, view, name, pixels);
        }
    }
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    chain.run(gpu, &mut encoder, cameras);
    gpu.queue.submit([encoder.finish()]);
}

fn read(gpu: &Gpu, chain: &Chain, name: &str) -> Image {
    chain.read(gpu, 0, name, 0).unwrap()
}

fn largest_difference(a: &[[f32; 4]], b: &[[f32; 4]], channels: usize) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter()
        .zip(b)
        .flat_map(|(a, b)| (0..channels).map(move |c| (a[c] - b[c]).abs()))
        .fold(0.0, f32::max)
}

/// `pixels` convolved along one axis with clamped edges, as `separable.wgsl` does.
fn cpu_line(pixels: &[[f32; 4]], [w, h]: [u32; 2], weights: &[f32], across: bool) -> Image {
    let (w, h) = (w as i64, h as i64);
    let r = i64::try_from(weights.len() / 2).unwrap();
    image([w as u32, h as u32], |x, y| {
        let mut sum = [0.0; 4];
        for i in -r..=r {
            let (mut sx, mut sy) = (x as i64, y as i64);
            if across {
                sx = (sx + i).clamp(0, w - 1);
            } else {
                sy = (sy + i).clamp(0, h - 1);
            }
            let p = pixels[usize::try_from(sy * w + sx).unwrap()];
            let weight = weights[usize::try_from(i + r).unwrap()];
            for c in 0..4 {
                sum[c] += weight * p[c];
            }
        }
        sum
    })
}

#[test]
fn kernels_add_up_to_one_and_are_symmetric() {
    for kernel in [
        Kernel::gaussian(5, 2.0),
        Kernel::gaussian(0, 1.0),
        Kernel::boxed(3),
    ] {
        let w = kernel.weights();
        assert_eq!(w.len(), 2 * kernel.radius() as usize + 1);
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-6, "{w:?}");
        assert!(w.iter().zip(w.iter().rev()).all(|(a, b)| a == b));
    }
    let bell = Kernel::gaussian(5, 2.0);
    assert!(bell.weights()[5] > bell.weights()[4] && bell.weights()[1] > bell.weights()[0]);
    assert!(
        Kernel::boxed(3)
            .weights()
            .iter()
            .all(|w| (w - 1.0 / 7.0).abs() < 1e-7)
    );
}

#[test]
fn halves_round_trip() {
    for x in [0.0, 1.0, -2.5, 0.333, 1000.0, 6e-5, 65504.0] {
        let back = f32_from(half_from(x));
        assert!((back - x).abs() <= x.abs() / 1000.0 + 1e-7, "{x} {back}");
    }
    assert!(f32_from(half_from(1e6)).is_infinite());
}

#[test]
fn halves_keep_nan_infinity_and_the_sign() {
    assert!(f32_from(half_from(f32::NAN)).is_nan());
    assert_eq!(f32_from(half_from(f32::NEG_INFINITY)), f32::NEG_INFINITY);
    assert_eq!(f32_from(half_from(-2.5)), -2.5);
    // Too small for 16 bits: zero, with its sign.
    assert_eq!(half_from(-1e-10), 0x8000);
}

#[test]
fn sizes_halve_to_at_least_one_pixel() {
    assert_eq!(Size::Frame(2).half(), Size::Frame(4));
    assert_eq!(Size::Fixed([5, 1]).half(), Size::Fixed([2, 1]));
    assert_eq!(Size::Volume(1).half(), Size::Volume(1));
    assert_eq!(Size::Volume(8).half().pixels([100, 100]), [4, 4, 4]);
}

#[test]
fn the_jitter_stays_inside_a_pixel_and_averages_to_its_middle() {
    let points: Vec<_> = (0..16).map(jitter).collect();
    assert!(points.iter().flatten().all(|v| (-0.5..0.5).contains(v)));
    let mean: [f32; 2] = [0, 1].map(|i| points.iter().map(|p| p[i]).sum::<f32>() / 16.0);
    assert!(mean.iter().all(|m| m.abs() < 0.05), "{mean:?}");
    assert_eq!(jitter(0), jitter(16));
    assert_ne!(jitter(0), jitter(1));
}

#[test]
fn a_separable_blur_matches_the_cpu() {
    let gpu = device();
    let size = [24, 16];
    let input = image(size, |x, y| {
        let i = y * 24 + x;
        [noise(i, 1), noise(i, 2) * 4.0, noise(i, 3), 1.0]
    });
    for kernel in [Kernel::gaussian(3, 1.5), Kernel::boxed(5)] {
        let mut passes = Passes::default();
        passes.blur(COLOR, "out", &kernel);
        let chain = run(&gpu, &passes, size, &[(COLOR, input.clone())]);
        let across = cpu_line(&input, size, kernel.weights(), true);
        let want = cpu_line(&across, size, kernel.weights(), false);
        let got = read(&gpu, &chain, "out");
        let error = largest_difference(&got, &want, 4);
        // Within what 16 bits keep, twice.
        check!(gpu, error < 6e-3, "{error}");
    }
}

#[test]
fn a_square_kernel_matches_the_cpu() {
    let gpu = device();
    let size = [17, 11];
    let input = image(size, |x, y| [noise(y * 17 + x, 7), 0.5, 0.0, 1.0]);
    let random: Vec<f32> = (0..25).map(|i| noise(i, 9) - 0.5).collect();
    for (side, weights) in [
        (3, vec![0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0]),
        (5, random),
    ] {
        let mut passes = Passes::default();
        passes.convolve(COLOR, "out", side, &weights);
        let chain = run(&gpu, &passes, size, &[(COLOR, input.clone())]);
        let half = i64::from(side / 2);
        let want = image(size, |x, y| {
            let mut sum = [0.0; 4];
            for dy in -half..=half {
                for dx in -half..=half {
                    let sx = (x as i64 + dx).clamp(0, 16);
                    let sy = (y as i64 + dy).clamp(0, 10);
                    let p = input[usize::try_from(sy * 17 + sx).unwrap()];
                    let w = weights
                        [usize::try_from((dy + half) * i64::from(side) + dx + half).unwrap()];
                    for c in 0..4 {
                        sum[c] += w * p[c];
                    }
                }
            }
            sum
        });
        let error = largest_difference(&read(&gpu, &chain, "out"), &want, 4);
        check!(gpu, error < 4e-3, "{side}: {error}");
    }
}

fn mean(pixels: &[[f32; 4]], channel: usize) -> f32 {
    #[allow(clippy::cast_precision_loss)]
    let n = pixels.len() as f32;
    pixels.iter().map(|p| p[channel]).sum::<f32>() / n
}

#[test]
fn downsampling_keeps_the_average_and_upsampling_adds() {
    let gpu = device();
    let size = [64, 32];
    #[allow(clippy::cast_precision_loss)]
    let smooth = image(size, |x, y| {
        let (x, y) = (x as f32, y as f32);
        [0.5 + 0.4 * (x * 0.2).sin() * (y * 0.3).cos(), 2.0, 0.0, 1.0]
    });
    let mut passes = Passes::default();
    let levels = passes.pyramid(COLOR, "level", 2);
    passes.upsample("level2", "level1", "up", 1.0, 2.0);
    let chain = run(&gpu, &passes, size, &[(COLOR, smooth.clone())]);
    let half = read(&gpu, &chain, &levels[0]);
    assert_eq!(half.len(), 32 * 16);
    let quarter = read(&gpu, &chain, &levels[1]);
    for level in [&half, &quarter] {
        check!(gpu, (mean(level, 0) - mean(&smooth, 0)).abs() < 0.01);
        check!(
            gpu,
            level.iter().all(|p| (p[1] - 2.0).abs() < 2e-3),
            "flat light stays"
        );
    }
    // The constant channel: 2 + 2 × 2.
    let up = read(&gpu, &chain, "up");
    check!(
        gpu,
        up.iter().all(|p| (p[1] - 6.0).abs() < 1e-2),
        "{:?}",
        up[0]
    );
}

#[test]
fn wide_blurs_spread_a_bright_pixel_and_keep_flat_light() {
    let gpu = device();
    let size = [64, 64];
    let spot = image(size, |x, y| {
        let bright = if (x, y) == (32, 32) { 100.0 } else { 0.0 };
        [bright, 0.75, 0.0, 1.0]
    });
    for name in ["dual", "kawase"] {
        let mut passes = Passes::default();
        if name == "dual" {
            passes.dual_blur(COLOR, "out", 3);
        } else {
            passes.kawase(COLOR, "out", &[0.0, 1.0, 2.0, 2.0, 3.0]);
        }
        let chain = run(&gpu, &passes, size, &[(COLOR, spot.clone())]);
        let out = read(&gpu, &chain, "out");
        let at = |x: usize, y: usize| out[y * 64 + x][0];
        check!(
            gpu,
            at(32, 32) < 20.0,
            "{name}: the peak spreads: {}",
            at(32, 32)
        );
        check!(
            gpu,
            at(36, 32) > 0.05 && at(32, 28) > 0.05,
            "{name}: light around it"
        );
        let total: f32 = out.iter().map(|p| p[0]).sum();
        check!(
            gpu,
            (total - 100.0).abs() < 15.0,
            "{name}: as much light: {total}"
        );
        check!(
            gpu,
            out.iter().all(|p| (p[1] - 0.75).abs() < 2e-3),
            "{name}: flat light stays"
        );
    }
}

#[test]
fn sobel_finds_known_edges() {
    let gpu = device();
    let size = [16, 8];
    let step = image(size, |x, _| {
        let right = x >= 8;
        let normal = if right {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let depth = if right { 20.0 } else { 10.0 };
        [f32::from(u8::from(right)), depth, normal[0], normal[1]]
    });
    let normals = image(size, |x, _| {
        if x >= 8 {
            [1.0, 0.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0, 0.0]
        }
    });
    let mut passes = Passes::default();
    passes.edges(COLOR, "luma", Edges::Luma);
    passes.edges(NORMALS, "normal_edges", Edges::Direction);
    let chain = run(
        &gpu,
        &passes,
        size,
        &[(COLOR, step.clone()), (NORMALS, normals)],
    );
    let luma = read(&gpu, &chain, "luma");
    let normal = read(&gpu, &chain, "normal_edges");
    for y in 0..8 {
        for x in 0..16 {
            let (l, n) = (luma[y * 16 + x], normal[y * 16 + x]);
            let on_edge = x == 7 || x == 8;
            check!(gpu, (l[0] > 0.5) == on_edge, "luma {x} {y}: {l:?}");
            check!(gpu, (n[0] > 0.5) == on_edge, "normals {x} {y}: {n:?}");
            if on_edge {
                // Brighter to the right, and the same up and down.
                check!(gpu, l[1] > 0.5 && l[2].abs() < 1e-3, "{l:?}");
            }
        }
    }
}

fn cpu_linear(raw: f32) -> f32 {
    let (near, far) = (crate::view::NEAR, crate::view::FAR);
    near * far / (far - raw * (far - near))
}

/// Writes the world position of each pixel from the depth, in a compute pass.
const POSITIONS: &str = "
@compute @workgroup_size(8, 4)
fn positions(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size)) {
        return;
    }
    let uv = (vec2f(id.xy) + 0.5) * frame.texel;
    let raw = textureLoad(depth, id.xy, 0).r;
    textureStore(output, id.xy, vec4f(world_position(uv, linear_depth(raw)), 1.0));
}
";

fn project(m: [[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
    let p = [p[0], p[1], p[2], 1.0];
    let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * p[c]).sum());
    [out[0] / out[3], out[1] / out[3], out[2] / out[3]]
}

#[allow(clippy::cast_precision_loss)]
fn ndc(x: usize, y: usize, [w, h]: [u32; 2]) -> [f32; 2] {
    [
        (x as f32 + 0.5) / w as f32 * 2.0 - 1.0,
        1.0 - (y as f32 + 0.5) / h as f32 * 2.0,
    ]
}

#[test]
fn depth_becomes_metres_and_positions_land_where_the_camera_saw_them() {
    let gpu = device();
    let size = [20, 12];
    let depth = image(size, |x, y| {
        [0.9 + 0.099 * noise(y * 20 + x, 4), 0.0, 0.0, 0.0]
    });
    let mut passes = Passes::default();
    passes.linear_depth("metres");
    passes.target(Target::new("world", Size::Frame(1), Format::Color));
    passes.pass(
        Pass::new("positions", POSITIONS, "positions", "world")
            .read("depth", DEPTH)
            .compute(),
    );
    let chain = run(&gpu, &passes, size, &[(DEPTH, depth.clone())]);
    let metres = read(&gpu, &chain, "metres");
    for (got, raw) in metres.iter().zip(&depth) {
        let want = cpu_linear(raw[0]);
        check!(
            gpu,
            (got[0] - want).abs() < want * 1e-4,
            "{} {want}",
            got[0]
        );
    }
    let world = read(&gpu, &chain, "world");
    let m = VIEW.matrix(20.0 / 12.0);
    for y in 0..12 {
        for x in 0..20 {
            let p = world[y * 20 + x];
            let [px, py, pz] = project(m, [p[0], p[1], p[2]]);
            let [nx, ny] = ndc(x, y, size);
            // 16 bits of a position some metres away.
            check!(
                gpu,
                (px - nx).abs() < 0.01 && (py - ny).abs() < 0.01,
                "{x} {y}: {px} {py}"
            );
            check!(gpu, (pz - depth[y * 20 + x][0]).abs() < 1e-3, "{pz}");
        }
    }
}

#[test]
fn the_depth_pyramid_keeps_the_nearest_of_each_block() {
    let gpu = device();
    let size = [30, 18];
    let depth = image(size, |x, y| {
        [0.5 + 0.49 * noise(y * 30 + x, 5), 0.0, 0.0, 0.0]
    });
    let mut passes = Passes::default();
    passes.depth_pyramid("hiz", 4, Reduce::Least);
    let chain = run(&gpu, &passes, size, &[(DEPTH, depth.clone())]);
    let mut below: Vec<f32> = depth.iter().map(|p| cpu_linear(p[0])).collect();
    let mut from = [30_usize, 18];
    for level in 0..4 {
        let got = chain.read(&gpu, 0, "hiz", level).unwrap();
        let to = [(30 >> level).max(1), (18 >> level).max(1)];
        assert_eq!(got.len(), to[0] * to[1], "level {level}");
        let want: Vec<f32> = if level == 0 {
            below.clone()
        } else {
            (0..to[0] * to[1])
                .map(|i| {
                    let p = [i % to[0], i / to[0]];
                    let start = [0, 1].map(|a| p[a] * from[a] / to[a]);
                    let end = [0, 1].map(|a| (start[a] + 1).max((p[a] + 1) * from[a] / to[a]));
                    let mut least = f32::MAX;
                    for y in start[1]..end[1] {
                        for x in start[0]..end[0] {
                            least = least.min(below[y * from[0] + x]);
                        }
                    }
                    least
                })
                .collect()
        };
        for (g, w) in got.iter().zip(&want) {
            check!(
                gpu,
                (g[0] - w).abs() <= w * 1e-5,
                "level {level}: {} {w}",
                g[0]
            );
        }
        below = want;
        from = to;
    }
}

#[test]
fn motion_follows_the_camera() {
    let gpu = device();
    let size = [16, 10];
    let depth = image(size, |x, y| {
        [0.95 + 0.04 * noise(y * 16 + x, 6), 0.0, 0.0, 0.0]
    });
    let mut passes = Passes::default();
    passes.motion("motion");
    let mut chain = Chain::new(&gpu, &passes).unwrap();
    chain.prepare(&gpu, size, 1);
    let moved = View {
        eye: Vec3::new(1.5, 6.2, 7.5),
        ..VIEW
    };
    let inputs = [(DEPTH, depth.clone())];
    frame(&gpu, &mut chain, &[camera(&VIEW, size)], &inputs);
    let still = read(&gpu, &chain, "motion");
    check!(
        gpu,
        still.iter().all(|p| p[0].abs() < 1e-4 && p[1].abs() < 1e-4),
        "no movement yet"
    );
    frame(&gpu, &mut chain, &[camera(&moved, size)], &inputs);
    let motion = read(&gpu, &chain, "motion");
    let aspect = 1.6;
    let (before, now) = (VIEW.matrix(aspect), moved.matrix(aspect));
    for y in 0..10 {
        for x in 0..16 {
            let [nx, ny] = ndc(x, y, size);
            let d = cpu_linear(depth[y * 16 + x][0]);
            let ray = moved.ray(aspect, nx, ny);
            // `ray` has length one, and the depth is along the camera's axis.
            let forward = (moved.target - moved.eye).normalized().unwrap();
            let p = moved.eye + ray * (d / ray.dot(forward));
            let [bx, by, _] = project(before, [p.x, p.y, p.z]);
            let [cx, cy, _] = project(now, [p.x, p.y, p.z]);
            let want = [(cx - bx) * 0.5, (by - cy) * 0.5];
            let got = motion[y * 16 + x];
            check!(
                gpu,
                (got[0] - want[0]).abs() < 2e-3 && (got[1] - want[1]).abs() < 2e-3,
                "{x} {y}: {got:?} {want:?}"
            );
        }
    }
}

#[test]
fn a_bilateral_blur_stays_on_its_side_of_a_depth_edge() {
    let gpu = device();
    let size = [32, 8];
    let color = image(size, |x, y| {
        let base = if x >= 16 { 1.0 } else { 0.0 };
        [base + 0.2 * (noise(y * 32 + x, 8) - 0.5), 0.0, 0.0, 1.0]
    });
    // 1 m on the left, 10 m on the right, in raw depth.
    let raw = |m: f32| {
        let (near, far) = (crate::view::NEAR, crate::view::FAR);
        (far - near * far / m) / (far - near)
    };
    let depth = image(size, |x, _| {
        [raw(if x >= 16 { 10.0 } else { 1.0 }), 0.0, 0.0, 0.0]
    });
    let mut passes = Passes::default();
    passes.linear_depth("metres");
    passes.bilateral(COLOR, "metres", "sharp", (4, 2.0), 50.0);
    passes.blur(COLOR, "soft", &Kernel::gaussian(4, 2.0));
    let chain = run(
        &gpu,
        &passes,
        size,
        &[(COLOR, color.clone()), (DEPTH, depth)],
    );
    let (sharp, soft) = (read(&gpu, &chain, "sharp"), read(&gpu, &chain, "soft"));
    let row = |img: &Image, x: usize| (0..8).map(|y| img[y * 32 + x][0]).sum::<f32>() / 8.0;
    check!(
        gpu,
        row(&soft, 15) > 0.15,
        "a plain blur crosses: {}",
        row(&soft, 15)
    );
    check!(
        gpu,
        row(&sharp, 15).abs() < 0.05,
        "this one doesn't: {}",
        row(&sharp, 15)
    );
    check!(gpu, (row(&sharp, 16) - 1.0).abs() < 0.05);
    // It still smooths each side.
    let spread = |img: &Image| {
        let left: Vec<f32> = (0..8)
            .flat_map(|y| (2..12).map(move |x| (y, x)))
            .map(|(y, x)| img[y * 32 + x][0])
            .collect();
        let m = left.iter().sum::<f32>() / 80.0;
        left.iter().map(|v| (v - m) * (v - m)).sum::<f32>() / 80.0
    };
    check!(gpu, spread(&sharp) < spread(&color) / 4.0);
}

#[test]
fn a_bilateral_upsample_keeps_a_depth_edge_sharp() {
    let gpu = device();
    let size = [32, 8];
    let raw = |m: f32| {
        let (near, far) = (crate::view::NEAR, crate::view::FAR);
        (far - near * far / m) / (far - near)
    };
    // The edge falls in the middle of a pixel of the half size.
    let edge = 17;
    let depth = image(size, |x, _| {
        [raw(if x >= edge { 10.0 } else { 1.0 }), 0.0, 0.0, 0.0]
    });
    let color = image(size, |x, _| [f32::from(u8::from(x >= edge)), 0.0, 0.0, 1.0]);
    let mut passes = Passes::default();
    passes.linear_depth("metres");
    passes.target(Target::new("small", Size::Frame(2), Format::Color));
    passes.target(Target::new("small_metres", Size::Frame(2), Format::Precise));
    passes.reduce(COLOR, "small", Reduce::Least);
    passes.reduce("metres", "small_metres", Reduce::Least);
    passes.target(Target::new("plain", Size::Frame(1), Format::Color));
    passes.copy("small", "plain", 1.0);
    passes.target(Target::new("sharp", Size::Frame(1), Format::Color));
    passes.bilateral_upsample("small", "small_metres", "metres", "sharp", 50.0);
    let chain = run(&gpu, &passes, size, &[(COLOR, color), (DEPTH, depth)]);
    let (sharp, plain) = (read(&gpu, &chain, "sharp"), read(&gpu, &chain, "plain"));
    let at = |img: &Image, x: usize| img[3 * 32 + x][0];
    check!(
        gpu,
        at(&plain, edge - 1) > 0.1 || at(&plain, edge) < 0.9,
        "a plain one blurs the edge"
    );
    check!(
        gpu,
        at(&sharp, edge - 2) < 0.05 && at(&sharp, edge + 1) > 0.95
    );
}

#[test]
fn the_average_luminance_matches_the_cpu() {
    let gpu = device();
    let size = [100, 60];
    let color = image(size, |x, y| {
        let i = y * 100 + x;
        [
            noise(i, 10) * 3.0,
            noise(i, 11),
            noise(i, 12) * 0.5 + 0.01,
            1.0,
        ]
    });
    let mut passes = Passes::default();
    passes.average_luminance(COLOR, "exposure");
    let chain = run(&gpu, &passes, size, &[(COLOR, color.clone())]);
    let got = read(&gpu, &chain, "exposure");
    assert_eq!(got.len(), 1);
    let luma = |p: &[f32; 4]| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2];
    let n = 6000.0;
    let average = color.iter().map(luma).sum::<f32>() / n;
    let log = color.iter().map(|p| luma(p).max(1e-5).log2()).sum::<f32>() / n;
    check!(
        gpu,
        (got[0][0] - average).abs() < average * 0.01,
        "{} {average}",
        got[0][0]
    );
    check!(gpu, (got[0][1] - log).abs() < 0.02, "{} {log}", got[0][1]);
}

#[test]
fn history_gathers_frames_and_forgets_on_a_cut() {
    let gpu = device();
    let size = [8, 8];
    let mut passes = Passes::default();
    passes.motion("motion");
    passes.accumulate(COLOR, "motion", "gathered", 0.1, false);
    let mut chain = Chain::new(&gpu, &passes).unwrap();
    chain.prepare(&gpu, size, 1);
    let flat = |v| image(size, move |_, _| [v, v, v, 1.0]);
    let depth = (DEPTH, image(size, |_, _| [0.9, 0.0, 0.0, 0.0]));
    let cameras = [camera(&VIEW, size)];
    frame(
        &gpu,
        &mut chain,
        &cameras,
        &[(COLOR, flat(1.0)), depth.clone()],
    );
    check!(
        gpu,
        (read(&gpu, &chain, "gathered")[0][0] - 1.0).abs() < 1e-3,
        "no history at first"
    );
    for i in 0..60 {
        let v = if i % 2 == 0 { 0.0 } else { 1.0 };
        frame(
            &gpu,
            &mut chain,
            &cameras,
            &[(COLOR, flat(v)), depth.clone()],
        );
    }
    let gathered = read(&gpu, &chain, "gathered")[0][0];
    check!(
        gpu,
        (gathered - 0.5).abs() < 0.06,
        "the average of the frames: {gathered}"
    );
    chain.clear_history();
    frame(&gpu, &mut chain, &cameras, &[(COLOR, flat(0.25)), depth]);
    check!(
        gpu,
        (read(&gpu, &chain, "gathered")[0][0] - 0.25).abs() < 1e-3
    );
}

#[test]
fn an_identity_table_changes_no_colour_and_another_grades_them() {
    let gpu = device();
    let size = [16, 4];
    let color = image(size, |x, y| {
        let i = y * 16 + x;
        [noise(i, 13), noise(i, 14), noise(i, 15), 1.0]
    });
    let identity = identity_lut(17);
    let inverted: std::sync::Arc<[[f32; 4]]> = identity
        .iter()
        .map(|c| [1.0 - c[0], 1.0 - c[1], 1.0 - c[2], 1.0])
        .collect();
    for (table, invert) in [(identity, false), (inverted, true)] {
        let mut passes = Passes::default();
        let mut lut = Target::new("lut", Size::Volume(17), Format::Color);
        lut.contents = Some(table);
        passes.target(lut);
        passes.grade(COLOR, "lut", "graded");
        let chain = run(&gpu, &passes, size, &[(COLOR, color.clone())]);
        let graded = read(&gpu, &chain, "graded");
        for (got, c) in graded.iter().zip(&color) {
            for i in 0..3 {
                let srgb = if c[i] <= 0.003_130_8 {
                    c[i] * 12.92
                } else {
                    1.055 * c[i].powf(1.0 / 2.4) - 0.055
                };
                let want = if invert { 1.0 - srgb } else { srgb };
                check!(
                    gpu,
                    (got[i] - want).abs() < 3e-3,
                    "{invert}: {} {want}",
                    got[i]
                );
            }
        }
    }
}

/// Writes the library's noise and sequences, to compare with the CPU.
const SEQUENCES: &str = "
@compute @workgroup_size(8, 8)
fn sequences(@builtin(global_invocation_id) id: vec3u) {
    if any(id.xy >= vec2u(frame.size)) {
        return;
    }
    let i = id.y * u32(frame.size.x) + id.x;
    textureStore(output, id.xy, vec4f(random(id.xy, 7u), halton(i + 1u, 2u), halton(i + 1u, 3u), r2(i).x));
}
";

#[test]
fn noise_and_sequences_match_the_cpu_in_every_pixel_of_a_compute_pass() {
    let gpu = device();
    // Not a multiple of the workgroup, which must still cover it.
    let size = [13, 7];
    let mut passes = Passes::default();
    passes.target(Target::new("out", Size::Frame(1), Format::Color));
    passes.pass(Pass::new("sequences", SEQUENCES, "sequences", "out").compute());
    let chain = run(&gpu, &passes, size, &[]);
    let got = read(&gpu, &chain, "out");
    let pcg = |v: u32| {
        let state = v.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
        let word = ((state >> ((state >> 28) + 4)) ^ state).wrapping_mul(277_803_737);
        (word >> 22) ^ word
    };
    for (i, p) in got.iter().enumerate() {
        let (x, y) = (
            u32::try_from(i % 13).unwrap(),
            u32::try_from(i / 13).unwrap(),
        );
        #[allow(clippy::cast_precision_loss)]
        let random = (pcg(x ^ pcg(y ^ pcg(7))) >> 8) as f32 / 16_777_216.0;
        let index = u32::try_from(i).unwrap();
        let [hx, hy] = jitter(index).map(|v| v + 0.5);
        #[allow(clippy::cast_precision_loss)]
        let r2 = (0.5 + index as f32 * 0.754_877_7).fract();
        let want = if index < 16 {
            [random, hx, hy, r2]
        } else {
            [random, p[1], p[2], r2]
        };
        for c in 0..4 {
            check!(
                gpu,
                (p[c] - want[c]).abs() < 2e-3,
                "{i}, {c}: {p:?} {want:?}"
            );
        }
    }
}

#[test]
fn two_views_have_their_own_cameras_and_history() {
    let gpu = device();
    let size = [12, 8];
    let mut passes = Passes::default();
    passes.target(Target::new("world", Size::Frame(1), Format::Color));
    passes.pass(
        Pass::new("positions", POSITIONS, "positions", "world")
            .read("depth", DEPTH)
            .compute(),
    );
    passes.motion("motion");
    passes.accumulate(COLOR, "motion", "gathered", 0.5, false);
    let mut chain = Chain::new(&gpu, &passes).unwrap();
    chain.prepare(&gpu, size, 2);
    // Two eyes, 6 cm apart, looking at the same point.
    let left = View {
        eye: VIEW.eye - Vec3::X * 0.03,
        ..VIEW
    };
    let right = View {
        eye: VIEW.eye + Vec3::X * 0.03,
        ..VIEW
    };
    let cameras = [camera(&left, size), camera(&right, size)];
    let depth = image(size, |_, _| [0.97, 0.0, 0.0, 0.0]);
    for (v, value) in [(0, 1.0), (1, 0.0)] {
        chain.write(&gpu, v, COLOR, &image(size, |_, _| [value; 4]));
        chain.write(&gpu, v, DEPTH, &depth);
    }
    frame(&gpu, &mut chain, &cameras, &[]);
    // Each view keeps its own history: write only the left one's colour again.
    chain.write(&gpu, 0, COLOR, &image(size, |_, _| [0.0; 4]));
    frame(&gpu, &mut chain, &cameras, &[]);
    let gathered = |v| chain.read(&gpu, v, "gathered", 0).unwrap()[0][0];
    check!(
        gpu,
        (gathered(0) - 0.5).abs() < 1e-3,
        "left: {}",
        gathered(0)
    );
    check!(gpu, gathered(1).abs() < 1e-3, "right: {}", gathered(1));
    for (v, view) in [(0, left), (1, right)] {
        let world = chain.read(&gpu, v, "world", 0).unwrap();
        let m = view.matrix(1.5);
        for (i, p) in world.iter().enumerate() {
            let [px, py, _] = project(m, [p[0], p[1], p[2]]);
            let [nx, ny] = ndc(i % 12, i / 12, size);
            check!(
                gpu,
                (px - nx).abs() < 0.01 && (py - ny).abs() < 0.01,
                "view {v}, {i}"
            );
        }
    }
    let [a, b] = [0, 1].map(|v| chain.read(&gpu, v, "world", 0).unwrap()[0][0]);
    check!(
        gpu,
        (a - b).abs() > 0.01,
        "the eyes see from other places: {a} {b}"
    );
}

fn error_of(passes: &Passes) -> String {
    check::plan(passes)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default()
}

#[test]
fn a_wrong_list_of_passes_says_what_is_wrong() {
    let plain = || {
        let mut passes = Passes::default();
        passes.copy(COLOR, "out", 1.0);
        passes
    };
    assert!(check::plan(&plain()).is_ok());
    let mut p = plain();
    p.passes[0].reads[0].target = "nothing".into();
    assert!(error_of(&p).contains("reads `nothing`, which isn't a target"));
    let mut p = plain();
    p.passes[0].writes = "nowhere".into();
    assert!(error_of(&p).contains("writes `nowhere`"));
    let mut p = plain();
    p.copy("later", "out", 1.0);
    p.passes.swap(0, 1);
    p.target(Target::new("later", Size::Frame(1), Format::Color));
    p.passes[0].reads[0].target = "later".into();
    assert!(
        error_of(&p).contains("reads `later` before passes wrote it"),
        "{}",
        error_of(&p)
    );
    let mut p = plain();
    p.passes[0].shader = "fn broken( {".into();
    let e = error_of(&p);
    assert!(e.starts_with("post pass `copy`:"), "{e}");
    let mut p = plain();
    p.passes[0].entry = "missing".into();
    assert!(error_of(&p).contains("no Fragment entry point `missing`"));
    let mut p = plain();
    p.passes[0].kind = Kind::Compute;
    assert!(error_of(&p).contains("no Compute entry point"));
    let mut p = plain();
    p.targets[0].name = "not a name".into();
    assert!(error_of(&p).contains("isn't a name"));
    let mut p = plain();
    p.targets
        .push(Target::new("color", Size::Frame(1), Format::Color));
    assert!(error_of(&p).contains("two targets are named `color`"));
    let mut p = plain();
    p.targets
        .push(Target::new("out", Size::Frame(1), Format::Color));
    assert!(error_of(&p).contains("two targets are named `out`"));
    let mut p = Passes::default();
    p.copy(DEPTH, NORMALS, 1.0);
    assert!(error_of(&p).contains("can't write `normals`"));
    let mut p = Passes::default();
    p.target(Target::new("lut", Size::Volume(4), Format::Color));
    p.copy(COLOR, "lut", 1.0);
    assert!(error_of(&p).contains("only a compute pass can write `lut`"));
    let mut p = Passes::default();
    let mut lut = Target::new("lut", Size::Volume(4), Format::Color);
    lut.contents = Some(identity_lut(3));
    p.target(lut);
    assert!(error_of(&p).contains("another size"));
    let mut p = Passes::default();
    p.motion("motion");
    p.accumulate(COLOR, "motion", "gathered", 0.5, false);
    p.accumulate(COLOR, "motion", "gathered", 0.5, false);
    assert!(error_of(&p).contains("writes `gathered` twice in a frame"));
    let mut p = Passes::default();
    p.copy(COLOR, "out", 1.0);
    p.pass(Pass::new("back", "", "x", "out").read_from("old", "out", Which::Before));
    assert!(error_of(&p).contains("`out` keeps no history"));
    let mut p = Passes::default();
    p.depth_pyramid("hiz", 3, Reduce::Least);
    p.pass(
        Pass::new("self", "", "x", "hiz")
            .read("all", "hiz")
            .level(1),
    );
    assert!(error_of(&p).contains("read another level"));
    let mut p = plain();
    p.targets[0].levels = 0;
    assert!(error_of(&p).contains("`out` can't have 0 levels"));
    let mut p = Passes::default();
    let mut lut = Target::new("lut", Size::Volume(4), Format::Color);
    lut.levels = 2;
    p.target(lut);
    assert!(error_of(&p).contains("`lut` can't have 2 levels"));
    let mut p = plain();
    p.targets[0].levels = 2;
    p.targets[0].history = true;
    assert!(error_of(&p).contains("`out` can't keep a history"));
    let mut p = plain();
    p.passes[0].level = 1;
    assert!(error_of(&p).contains("`out` has no level 1"));
    let mut p = plain();
    p.passes[0].reads[0].name = "output".into();
    assert!(error_of(&p).contains("`output` isn't a name WGSL allows"));
    let mut p = plain();
    p.passes[0] = p.passes[0].clone().read("source", DEPTH);
    assert!(error_of(&p).contains("reads two targets as `source`"));
    let mut p = Passes::default();
    p.depth_pyramid("hiz", 3, Reduce::Least);
    p.target(Target::new("out", Size::Frame(1), Format::Color));
    p.pass(Pass::new("early", "", "x", "out").read_from("small", "hiz", Which::Level(3)));
    assert!(
        error_of(&p).contains("reads level 3 of `hiz` before passes wrote it"),
        "{}",
        error_of(&p)
    );
    let mut p = Passes::default();
    p.depth_pyramid("hiz", 3, Reduce::Least);
    p.pass(
        Pass::new("same", "", "x", "hiz")
            .read_from("small", "hiz", Which::Level(1))
            .level(1),
    );
    assert!(error_of(&p).contains("reads and writes level 1 of `hiz`"));
}

#[test]
fn a_pass_that_reads_what_it_writes_gets_a_second_texture() {
    let mut passes = Passes::default();
    passes.copy(COLOR, COLOR, 2.0);
    passes.copy(COLOR, COLOR, 2.0);
    let plan = check::plan(&passes).unwrap();
    let slots: Vec<_> = plan
        .steps
        .iter()
        .map(|s| (s.reads[0].slot, s.write.slot))
        .collect();
    use check::Slot::Fixed;
    assert_eq!(slots, [(Fixed(0), Fixed(1)), (Fixed(1), Fixed(0))]);
    assert_eq!(plan.targets[0].slots, 2);
}

#[test]
fn a_pass_left_out_at_a_small_size_keeps_the_texture_it_would_have_swapped() {
    let gpu = device();
    let mut passes = Passes::default();
    let mut mips = Target::new("mips", Size::Frame(1), Format::Color);
    mips.levels = 2;
    passes.target(mips);
    passes.copy(COLOR, "mips", 1.0);
    passes.pass(
        Pass::new("mip", COPY_LEVEL, "copy_level", "mips")
            .read_from("source", "mips", Which::Level(0))
            .level(1),
    );
    passes.copy(COLOR, "out", 1.0);
    // Reads and writes `out`, so it swaps its textures, and needs level 1, which 1 × 1 lacks.
    passes.pass(
        Pass::new("add", ADD, "add", "out")
            .read("base", "out")
            .read_from("small", "mips", Which::Level(1)),
    );
    passes.copy("out", "twice", 2.0);
    let mut chain = Chain::new(&gpu, &passes).unwrap_or_else(|e| panic!("{e}"));
    for size in [[4, 4], [1, 1]] {
        chain.prepare(&gpu, size, 1);
        let colour = image(size, |_, _| [0.25, 0.5, 0.75, 1.0]);
        frame(&gpu, &mut chain, &[camera(&VIEW, size)], &[(COLOR, colour)]);
    }
    let (out, twice) = (read(&gpu, &chain, "out"), read(&gpu, &chain, "twice"));
    assert_eq!(
        (out.len(), twice.len()),
        (1, 1),
        "the size of the last frame"
    );
    check!(gpu, out == [[0.25, 0.5, 0.75, 1.0]], "{out:?}");
    check!(gpu, twice == [[0.5, 1.0, 1.5, 2.0]], "{twice:?}");
}

const COPY_LEVEL: &str = "
@fragment
fn copy_level(in: Varying) -> @location(0) vec4f {
    return textureLoad(source, vec2i(in.position.xy) * 2, 0);
}
";

const ADD: &str = "
@fragment
fn add(in: Varying) -> @location(0) vec4f {
    return textureLoad(base, vec2i(in.position.xy), 0) + textureLoad(small, vec2i(0), 0);
}
";

fn every_primitive() -> Passes {
    let mut p = Passes {
        jitter: true,
        ..Passes::default()
    };
    p.blur(COLOR, "blurred", &Kernel::gaussian(2, 1.0));
    p.convolve(
        COLOR,
        "sharp",
        3,
        &[0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0],
    );
    p.pyramid(COLOR, "level", 3);
    p.upsample("level3", "level2", "up", 1.0, 1.0);
    p.dual_blur(COLOR, "dual", 2);
    p.kawase(COLOR, "kawase", &[0.0, 1.0]);
    p.edges(COLOR, "edges", Edges::Luma);
    p.edges(NORMALS, "normal_edges", Edges::Direction);
    p.average_luminance(COLOR, "exposure");
    p.linear_depth("metres");
    p.edges("metres", "depth_edges", Edges::Relative);
    p.depth_pyramid("hiz", 5, Reduce::Least);
    p.motion("motion");
    p.bilateral(COLOR, "metres", "smooth", (2, 1.0), 10.0);
    p.target(Target::new("small_metres", Size::Frame(2), Format::Precise));
    p.reduce("metres", "small_metres", Reduce::Least);
    p.bilateral_upsample("level1", "small_metres", "metres", "smooth", 10.0);
    p.accumulate(COLOR, "motion", "gathered", 0.1, true);
    let mut lut = Target::new("lut", Size::Volume(8), Format::Color);
    lut.contents = Some(identity_lut(8));
    p.target(lut);
    p.grade("gathered", "lut", COLOR);
    p.target(Target::new("world", Size::Frame(1), Format::Color));
    p.pass(
        Pass::new("positions", POSITIONS, "positions", "world")
            .read("depth", DEPTH)
            .compute(),
    );
    p
}

/// Writes a cube of colours, in a compute pass.
const CUBE: &str = "
@compute @workgroup_size(4, 4, 4)
fn cube(@builtin(global_invocation_id) id: vec3u) {
    textureStore(output, id, vec4f(vec3f(id) / 4.0, 1.0));
}
";

/// Writes each pixel's column to a precise target, in a compute pass.
const COLUMNS: &str = "
@compute @workgroup_size(8, 8)
fn columns(@builtin(global_invocation_id) id: vec3u) {
    textureStore(output, id.xy, vec4f(f32(id.x), 0.0, 0.0, 1.0));
}
";

/// The rest of the choices of the primitives, and compute passes that write a volume and a
/// precise target.
fn other_choices() -> Passes {
    let mut p = Passes::default();
    p.linear_depth("metres");
    p.edges("metres", "value_edges", Edges::Value);
    p.target(Target::new("most", Size::Fixed([5, 3]), Format::Precise));
    p.reduce("metres", "most", Reduce::Most);
    p.target(Target::new("cube", Size::Volume(4), Format::Color));
    p.pass(Pass::new("cube", CUBE, "cube", "cube").compute());
    p.target(Target::new("exact", Size::Frame(1), Format::Precise));
    p.pass(Pass::new("columns", COLUMNS, "columns", "exact").compute());
    p
}

#[test]
fn the_calls_to_wgpu_are_valid_for_the_other_choices() {
    let gpu = device();
    let mut chain = Chain::new(&gpu, &other_choices()).unwrap_or_else(|e| panic!("{e}"));
    let size = [10, 6];
    chain.prepare(&gpu, size, 1);
    // The same size again keeps the targets, and what they hold.
    let input: *const wgpu::Texture = chain.input(0, DEPTH);
    chain.prepare(&gpu, size, 1);
    assert!(std::ptr::eq(input, chain.input(0, DEPTH)));
    assert_eq!(chain.input(0, COLOR).format(), Format::Color.wgpu());
    let depth = image(size, |_, _| [0.9, 0.0, 0.0, 0.0]);
    frame(&gpu, &mut chain, &[camera(&VIEW, size)], &[(DEPTH, depth)]);
    let most = chain.output(0, "most");
    assert_eq!([most.width(), most.height()], [5, 3]);
    assert_eq!(read(&gpu, &chain, "most").len(), 15);
    let exact = read(&gpu, &chain, "exact");
    assert_eq!(exact.len(), 60);
    check!(gpu, exact[3] == [3.0, 0.0, 0.0, 1.0], "{:?}", exact[3]);
    // Without `jitter`, and for a view it doesn't have, the camera stays in the middle.
    assert_eq!(chain.jitter(0), [0.0; 2]);
    assert_eq!(chain.jitter(7), [0.0; 2]);
}

#[test]
fn a_precise_target_reads_back_what_was_written() {
    let gpu = device();
    let mut passes = Passes::default();
    passes.target(Target::new("exact", Size::Frame(1), Format::Precise));
    let mut chain = Chain::new(&gpu, &passes).unwrap_or_else(|e| panic!("{e}"));
    let size = [7, 3];
    chain.prepare(&gpu, size, 1);
    // More than 16 bits keep.
    let pixels = image(size, |x, y| {
        [1000.0 + 0.001 * (y * 7 + x) as f32, 0.0, 0.0, 1.0]
    });
    chain.write(&gpu, 0, "exact", &pixels);
    let back = read(&gpu, &chain, "exact");
    assert_eq!(back.len(), pixels.len());
    check!(gpu, back == pixels, "{back:?}");
}

/// wgpu checks each call, also on a device that draws nothing, such as on CI.
#[test]
fn the_calls_to_wgpu_are_valid_for_every_primitive_and_two_views() {
    let gpu = Gpu::noop();
    let mut chain = Chain::new(&gpu, &every_primitive()).unwrap_or_else(|e| panic!("{e}"));
    chain.prepare(&gpu, [40, 24], 2);
    let size = [40, 24];
    let cameras = [camera(&VIEW, size), camera(&VIEW, size)];
    for _ in 0..3 {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        chain.run(&gpu, &mut encoder, &cameras);
        gpu.queue.submit([encoder.finish()]);
    }
    assert_ne!(chain.jitter(0), [0.0; 2]);
    // A size too small for all levels of the pyramid leaves those passes out.
    chain.prepare(&gpu, [3, 2], 1);
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    chain.run(&gpu, &mut encoder, &cameras[..1]);
    gpu.queue.submit([encoder.finish()]);
}

#[test]
fn a_shader_that_wgpu_refuses_is_an_error_not_a_crash() {
    let gpu = Gpu::noop();
    let mut passes = Passes::default();
    passes.target(Target::new("exact", Size::Frame(1), Format::Precise));
    passes.linear_depth("metres");
    // Naga is happy, but a precise target can't be filtered.
    passes.pass(
        Pass::new(
            "filters",
            "@fragment fn f(in: Varying) -> @location(0) vec4f { return bilinear(m, in.uv); }",
            "f",
            "exact",
        )
        .read("m", "metres"),
    );
    let e = Chain::new(&gpu, &passes)
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    assert!(e.starts_with("post passes:"), "{e}");
}

/// The members of `Frame` in the prelude, where `FrameData` has them.
#[test]
fn the_prelude_finds_the_frame_where_it_is() {
    use std::mem::offset_of;
    use wgpu::naga;
    let source = format!("{PRELUDE}{LIBRARY}");
    let module = naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
    let ty = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("Frame"))
        .unwrap()
        .1;
    let naga::TypeInner::Struct { members, span } = &ty.inner else {
        panic!()
    };
    let found: Vec<_> = members
        .iter()
        .map(|m| (m.name.clone().unwrap(), m.offset as usize))
        .collect();
    let expected = [
        ("size", offset_of!(FrameData, size)),
        ("texel", offset_of!(FrameData, texel)),
        ("jitter", offset_of!(FrameData, jitter)),
        ("ray", offset_of!(FrameData, ray)),
        ("near", offset_of!(FrameData, near)),
        ("far", offset_of!(FrameData, far)),
        ("index", offset_of!(FrameData, index)),
        ("history", offset_of!(FrameData, history)),
        (
            "picture_from_world",
            offset_of!(FrameData, picture_from_world),
        ),
        (
            "previous_picture_from_world",
            offset_of!(FrameData, previous_picture_from_world),
        ),
        ("eye", offset_of!(FrameData, eye)),
        ("view", offset_of!(FrameData, view)),
        ("right", offset_of!(FrameData, right)),
        ("up", offset_of!(FrameData, up)),
        ("forward", offset_of!(FrameData, forward)),
    ];
    let expected: Vec<_> = expected
        .iter()
        .map(|(n, o)| ((*n).to_owned(), *o))
        .collect();
    assert_eq!(found, expected);
    assert_eq!(*span as usize, size_of::<FrameData>());
}

#[test]
fn a_jittered_camera_moves_the_picture_by_that_many_pixels() {
    let size = [200, 100];
    let c = camera(&VIEW, size);
    let m = c.jittered([0.5, -0.25], size);
    let p = [0.3, 0.2, -0.4];
    let (a, b) = (project(c.picture_from_world, p), project(m, p));
    assert!((b[0] - a[0] - 0.5 * 2.0 / 200.0).abs() < 1e-5);
    assert!((b[1] - a[1] - 0.25 * 2.0 / 100.0).abs() < 1e-5);
    assert!((b[2] - a[2]).abs() < 1e-6);
}

/// Nothing resolves a jittered scene over time yet (#409), so the built-in stages, all of them
/// with their defaults, must leave the scene's camera still.
#[test]
fn the_default_pipeline_leaves_the_scene_camera_still() {
    let config = "[[stage]]\nuse = \"gtao\"\n[[stage]]\nuse = \"bloom\"\n\
                  [[stage]]\nuse = \"tone_map\"\n[[stage]]\nuse = \"fxaa\"\n";
    let passes = Stages::built_in()
        .pipeline(config)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(!passes.jitter);
    let gpu = Gpu::noop();
    let mut chain = Chain::new(&gpu, &passes).unwrap_or_else(|e| panic!("{e}"));
    let size = [40, 24];
    chain.prepare(&gpu, size, 1);
    for _ in 0..4 {
        assert_eq!(chain.jitter(0), [0.0; 2]);
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        chain.run(&gpu, &mut encoder, &[camera(&VIEW, size)]);
        gpu.queue.submit([encoder.finish()]);
    }
}

/// A stage that uses every step a stage file has, and each choice of them.
const EVERY_STEP: &str = r#"
jitter = true

[parameters]
sigma = 1.5
blend = 0.1

[[targets]]
name = "small_metres"
divide = 2
precise = true

[[targets]]
name = "fixed"
pixels = [5, 3]

[[targets]]
name = "kept"
history = true

[[targets]]
name = "world"

[[targets]]
name = "mixed"

[[steps]]
use = "copy"
from = "color"
to = "copied"
factor = 2.0

[[steps]]
use = "copy"
from = "color"
to = "kept"

[[steps]]
use = "blur"
from = "color"
to = "gauss"
radius = 2
sigma = "sigma"

[[steps]]
use = "blur"
from = "color"
to = "boxed"
radius = 2
kernel = "box"

[[steps]]
use = "convolve"
from = "color"
to = "sharp"
side = 3
weights = [0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0]

[[steps]]
use = "downsample"
from = "color"
to = "half"

[[steps]]
use = "pyramid"
from = "color"
name = "level"
levels = 3

[[steps]]
use = "upsample"
small = "level3"
large = "level2"
to = "up"
radius = 1.5
weight = 0.5

[[steps]]
use = "dual_blur"
from = "color"
to = "dual"
levels = 2

[[steps]]
use = "kawase"
from = "color"
to = "kawase"
offsets = [0.0, "sigma"]

[[steps]]
use = "linear_depth"
to = "metres"

[[steps]]
use = "edges"
from = "color"
to = "luma_edges"
of = "luma"

[[steps]]
use = "edges"
from = "metres"
to = "value_edges"
of = "value"

[[steps]]
use = "edges"
from = "metres"
to = "depth_edges"
of = "relative"

[[steps]]
use = "edges"
from = "normals"
to = "normal_edges"
of = "direction"

[[steps]]
use = "luminance"
from = "color"
to = "luma"

[[steps]]
use = "average_luminance"
from = "color"
to = "exposure"

[[steps]]
use = "reduce"
from = "metres"
to = "small_metres"
how = "least"

[[steps]]
use = "reduce"
from = "color"
to = "fixed"
how = "most"

[[steps]]
use = "reduce"
from = "copied"
to = "fixed"

[[steps]]
use = "depth_pyramid"
to = "hiz"
levels = 3
how = "least"

[[steps]]
use = "motion"
to = "motion"

[[steps]]
use = "bilateral"
from = "color"
depth = "metres"
to = "smooth"
radius = 2
sigma = "sigma"
sharpness = 10.0

[[steps]]
use = "bilateral_upsample"
small = "level1"
small_depth = "small_metres"
depth = "metres"
to = "smooth"
sharpness = 10.0

[[steps]]
use = "accumulate"
current = "color"
motion = "motion"
to = "gathered"
blend = "blend"
clamp = true

[[steps]]
use = "pass"
shader = "world.wgsl"
entry = "positions"
compute = true
reads = { depth = "depth" }
writes = "world"

[[steps]]
use = "pass"
label = "old and small"
shader = "blend.wgsl"
entry = "blend_old"
reads = { old = "kept@before", small = "hiz@2" }
writes = "mixed"
values = ["blend", 0.5]
"#;

const BLEND_OLD: &str = "
@fragment
fn blend_old(in: Varying) -> @location(0) vec4f {
    return textureLoad(old, vec2i(in.position.xy), 0) * values[0] + textureLoad(small, vec2i(0), 0);
}
";

/// [`EVERY_STEP`] written with the methods of [`Passes`], for a stage named `all`.
fn every_step(sigma: f32) -> Passes {
    let mut p = Passes {
        jitter: true,
        ..Passes::default()
    };
    p.target(Target::new(
        "all_small_metres",
        Size::Frame(2),
        Format::Precise,
    ));
    p.target(Target::new("all_fixed", Size::Fixed([5, 3]), Format::Color));
    let mut kept = Target::new("all_kept", Size::Frame(1), Format::Color);
    kept.history = true;
    p.target(kept);
    p.target(Target::new("all_world", Size::Frame(1), Format::Color));
    p.target(Target::new("all_mixed", Size::Frame(1), Format::Color));
    p.copy(COLOR, "all_copied", 2.0);
    p.copy(COLOR, "all_kept", 1.0);
    p.blur(COLOR, "all_gauss", &Kernel::gaussian(2, sigma));
    p.blur(COLOR, "all_boxed", &Kernel::boxed(2));
    p.convolve(
        COLOR,
        "all_sharp",
        3,
        &[0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0],
    );
    p.downsample(COLOR, "all_half");
    p.pyramid(COLOR, "all_level", 3);
    p.upsample("all_level3", "all_level2", "all_up", 1.5, 0.5);
    p.dual_blur(COLOR, "all_dual", 2);
    p.kawase(COLOR, "all_kawase", &[0.0, sigma]);
    p.linear_depth("all_metres");
    p.edges(COLOR, "all_luma_edges", Edges::Luma);
    p.edges("all_metres", "all_value_edges", Edges::Value);
    p.edges("all_metres", "all_depth_edges", Edges::Relative);
    p.edges(NORMALS, "all_normal_edges", Edges::Direction);
    p.luminance(COLOR, "all_luma");
    p.average_luminance(COLOR, "all_exposure");
    p.reduce("all_metres", "all_small_metres", Reduce::Least);
    p.reduce(COLOR, "all_fixed", Reduce::Most);
    p.reduce("all_copied", "all_fixed", Reduce::Average);
    p.depth_pyramid("all_hiz", 3, Reduce::Least);
    p.motion("all_motion");
    p.bilateral(COLOR, "all_metres", "all_smooth", (2, sigma), 10.0);
    p.bilateral_upsample(
        "all_level1",
        "all_small_metres",
        "all_metres",
        "all_smooth",
        10.0,
    );
    p.accumulate(COLOR, "all_motion", "all_gathered", 0.1, true);
    p.pass(
        Pass::new("positions", POSITIONS, "positions", "all_world")
            .read("depth", DEPTH)
            .compute(),
    );
    p.pass(
        Pass::new("old and small", BLEND_OLD, "blend_old", "all_mixed")
            .read_from("old", "all_kept", Which::Before)
            .read_from("small", "all_hiz", Which::Level(2))
            .values(&[0.1, 0.5]),
    );
    for pass in &mut p.passes {
        pass.label = format!("all: {}", pass.label);
    }
    p
}

fn all_stages() -> Stages {
    Stages::default().with_files([
        ("stages/all/stage.toml", EVERY_STEP),
        ("stages/all/world.wgsl", POSITIONS),
        ("all/blend.wgsl", BLEND_OLD),
    ])
}

#[test]
fn a_stage_file_gives_the_passes_its_steps_name() {
    let stages = all_stages();
    let passes = stages.pipeline("[[stage]]\nuse = \"all\"\n").unwrap();
    assert_eq!(passes, every_step(1.5));
    // A parameter of the game replaces the default, as a float or an integer.
    let passes = stages
        .pipeline("[[stage]]\nuse = \"all\"\nsigma = 2.5\n")
        .unwrap();
    assert_eq!(passes, every_step(2.5));
    let passes = stages
        .pipeline("[[stage]]\nuse = \"all\"\nsigma = 3\n")
        .unwrap();
    assert_eq!(passes, every_step(3.0));
    let e = stages.pipeline("[[stage]]\nsigma = 3\n").unwrap_err();
    assert!(e.to_string().contains("stage 1 says no `use"), "{e}");
}

#[test]
fn the_passes_of_every_step_are_valid_for_wgpu() {
    let gpu = device();
    let passes = all_stages().pipeline("[[stage]]\nuse = \"all\"\n").unwrap();
    let mut chain = Chain::new(&gpu, &passes).unwrap_or_else(|e| panic!("{e}"));
    chain.prepare(&gpu, [24, 16], 1);
    let size = [24, 16];
    let depth = image(size, |_, _| [0.9, 0.0, 0.0, 0.0]);
    for _ in 0..2 {
        frame(
            &gpu,
            &mut chain,
            &[camera(&VIEW, size)],
            &[(DEPTH, depth.clone())],
        );
    }
    let fixed = read(&gpu, &chain, "all_fixed");
    assert_eq!(fixed.len(), 15);
}

#[test]
fn a_stage_without_a_budget_says_so_and_a_file_outside_a_stage_is_left_out() {
    let stages = all_stages().with_files([("readme.md", "Not a stage.")]);
    assert_eq!(stages.names().collect::<Vec<_>>(), ["all"]);
    let e = stages.budget("all").unwrap_err().to_string();
    assert!(e.contains("`all`: its stage.toml says no `budget`"), "{e}");
    let e = stages.budget("none").unwrap_err().to_string();
    assert!(
        e.contains("there is no post stage `none`. There are: all"),
        "{e}"
    );
}

#[test]
fn a_depth_pyramid_keeps_the_least_or_the_most() {
    for (how, mode) in [
        (Reduce::Average, 0.0),
        (Reduce::Least, 1.0),
        (Reduce::Most, 2.0),
        (Reduce::First, 3.0),
    ] {
        let mut passes = Passes::default();
        passes.depth_pyramid("hiz", 3, how);
        let levels: Vec<_> = passes.passes[1..]
            .iter()
            .map(|p| (p.level, p.values.clone()))
            .collect();
        assert_eq!(levels, [(1, vec![mode]), (2, vec![mode])], "{how:?}");
    }
}

fn gtao() -> Passes {
    Stages::built_in()
        .pipeline("[[stage]]\nuse = \"gtao\"\n")
        .unwrap_or_else(|e| panic!("{e}"))
}

#[test]
fn gtao_builds_its_half_size_depth_from_the_pixel_it_samples() {
    let passes = gtao();
    let half: Vec<_> = passes
        .passes
        .iter()
        .filter(|p| p.writes == "gtao_half_depth")
        .map(|p| (p.label.as_str(), p.values.clone()))
        .collect();
    assert_eq!(half, [("gtao: reduce", vec![3.0])]);
}

/// The half-size depth of GTAO keeps one texel per pixel, so it must not walk the whole block first.
#[test]
fn reduce_returns_the_top_left_before_it_walks_the_block() {
    use wgpu::naga::{self, Block, Statement};
    // Whether `block` returns before its first loop, also from inside an `if` or a `switch`.
    fn returns_before_a_loop(block: &Block) -> Option<bool> {
        for statement in block.iter() {
            let found = match statement {
                Statement::Return { .. } => Some(true),
                Statement::Loop { .. } => Some(false),
                Statement::If { accept, reject, .. } => {
                    returns_before_a_loop(accept).or_else(|| returns_before_a_loop(reject))
                }
                Statement::Block(inner) => returns_before_a_loop(inner),
                Statement::Switch { cases, .. } => {
                    cases.iter().find_map(|c| returns_before_a_loop(&c.body))
                }
                _ => None,
            };
            if found.is_some() {
                return found;
            }
        }
        None
    }
    let plan = check::plan(&gtao()).unwrap_or_else(|e| panic!("{e}"));
    let step = plan
        .steps
        .iter()
        .find(|s| s.label == "gtao: reduce")
        .unwrap();
    let module = naga::front::wgsl::parse_str(&step.source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&step.source)));
    let entry = module
        .entry_points
        .iter()
        .find(|e| e.name == "reduce")
        .unwrap();
    assert_eq!(returns_before_a_loop(&entry.function.body), Some(true));
}

#[test]
fn gtao_keeps_the_top_left_depth_of_a_block_on_a_silhouette() {
    let gpu = device();
    // Odd, so that the last column and row of the frame are left out of the half size.
    let size = [13, 9];
    // Most 2×2 blocks mix a near and a far surface, some with the near one at the top left.
    let raw = |x: usize, y: usize| {
        if (x + y / 2).is_multiple_of(3) {
            0.2
        } else {
            0.95
        }
    };
    let depth = image(size, |x, y| [raw(x, y), 0.0, 0.0, 0.0]);
    let chain = run(&gpu, &gtao(), size, &[(DEPTH, depth)]);
    let half = read(&gpu, &chain, "gtao_half_depth");
    assert_eq!(half.len(), 6 * 4);
    for (i, got) in half.iter().enumerate() {
        let (x, y) = (i % 6, i / 6);
        let want = cpu_linear(raw(x * 2, y * 2));
        check!(
            gpu,
            (got[0] - want).abs() <= want * 1e-5,
            "pixel {x}, {y}: {} {want}",
            got[0]
        );
    }
}
