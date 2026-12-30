//! Draws the key frame of each sample and checks what it shows. A machine without a graphics card
//! skips these, and says so.
#![cfg(not(target_arch = "wasm32"))]

use kepler_math::Vec3;
use kepler_render::{Canvas, Gpu};
use kepler_render_samples::samples::{self, materials};
use kepler_render_samples::{Drawer, Sample, State};
use std::io::Write;

const SIZE: [u32; 2] = [320, 180];
/// Frames before the picture, so that the history of GTAO has settled.
const SETTLE: u32 = 6;

fn gpu() -> Option<Gpu> {
    match pollster::block_on(Gpu::new()) {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            // `eprintln!` would be hidden, because the test passes.
            let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
            None
        }
    }
}

struct Shot {
    rgba: Vec<u8>,
}

impl Shot {
    /// The key frame of `sample` with `state`, without the panel.
    fn new(gpu: &Gpu, sample: &Sample, state: &State) -> Self {
        let canvas = Canvas::new(gpu, SIZE);
        let mut drawer = Drawer::new(gpu, Canvas::FORMAT);
        drawer.set(gpu, sample, state);
        assert_eq!(drawer.error(), None, "{}", sample.name);
        for _ in 0..SETTLE {
            drawer.draw(gpu, &canvas.frame(), sample, state, sample.key_time, None);
        }
        Self {
            rgba: canvas.read(gpu).unwrap(),
        }
    }

    fn pixel(&self, x: usize, y: usize) -> [i32; 3] {
        let i = (y * SIZE[0] as usize + x) * 4;
        [0, 1, 2].map(|c| i32::from(self.rgba[i + c]))
    }

    fn light(&self, x: usize, y: usize) -> i32 {
        self.pixel(x, y).iter().sum()
    }

    /// The light around where `p` is in the picture, three by three pixels.
    fn light_at(&self, sample: &Sample, state: &State, p: Vec3) -> i32 {
        let [x, y] = place(sample, state, p);
        let mut sum = 0;
        for dy in 0..3 {
            for dx in 0..3 {
                sum += self.light(x + dx - 1, y + dy - 1);
            }
        }
        sum / 9
    }

    /// Squared differences between neighbours, across and down, over a part of the picture. A
    /// smoother picture has less.
    fn roughness(&self, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> f64 {
        let mut sum = 0.0;
        for y in ys {
            for x in xs.clone() {
                let here = f64::from(self.light(x, y));
                let d1 = here - f64::from(self.light(x + 1, y));
                let d2 = here - f64::from(self.light(x, y + 1));
                sum += d1 * d1 + d2 * d2;
            }
        }
        sum
    }

    /// Mean light of the pixels in a rectangle.
    #[allow(clippy::cast_precision_loss)]
    fn mean(&self, xs: std::ops::Range<usize>, ys: std::ops::Range<usize>) -> f64 {
        let count = xs.len() * ys.len();
        let mut sum = 0.0;
        for y in ys {
            for x in xs.clone() {
                sum += f64::from(self.light(x, y));
            }
        }
        sum / count as f64
    }
}

/// Where `p` lands in the picture of the first view, in pixels.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn place(sample: &Sample, state: &State, p: Vec3) -> [usize; 2] {
    let scene = (sample.scene)(state, sample.key_time);
    let view = state.turned(scene.views[0]);
    let [w, h] = SIZE.map(|n| n as f32);
    let m = view.matrix(w / h);
    let v = [p.x, p.y, p.z, 1.0];
    let out: [f32; 4] = std::array::from_fn(|r| (0..4).map(|c| m[c][r] * v[c]).sum());
    let (x, y) = (out[0] / out[3], out[1] / out[3]);
    let px = ((x * 0.5 + 0.5) * w) as usize;
    let py = ((0.5 - y * 0.5) * h) as usize;
    assert!(px > 1 && py > 1 && px < SIZE[0] as usize - 2 && py < SIZE[1] as usize - 2);
    [px, py]
}

fn with(sample: &Sample, change: &[(&'static str, bool)]) -> State {
    let mut state = State::new(sample);
    for (id, on) in change {
        state.on.insert(id, *on);
    }
    state
}

#[test]
fn every_sample_draws_something_with_its_post_effects() {
    let Some(gpu) = gpu() else { return };
    for sample in samples::all() {
        let state = State::new(&sample);
        let shot = Shot::new(&gpu, &sample, &state);
        let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
        let lights: Vec<i32> = (0..h)
            .step_by(7)
            .flat_map(|y| (0..w).step_by(7).map(move |x| (x, y)))
            .map(|(x, y)| shot.light(x, y))
            .collect();
        let (least, most) = (lights.iter().min().unwrap(), lights.iter().max().unwrap());
        assert!(most - least > 150, "{}: {least} to {most}", sample.name);
    }
}

#[test]
fn materials_pictures_and_normal_maps_change_their_rows_only() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("materials").unwrap();
    // The probe would show the other rows in each sphere.
    let all = with(&sample, &[("probes", false)]);
    let plain = with(
        &sample,
        &[("pictures", false), ("normals", false), ("probes", false)],
    );
    let (a, b) = (
        Shot::new(&gpu, &sample, &all),
        Shot::new(&gpu, &sample, &plain),
    );
    // A sphere at its middle, and a bit up and to the left, where the sun comes from.
    let near = |row, column| materials::place(row, column) + Vec3::new(-0.15, 0.2, 0.3);
    for column in 0..5 {
        let (x, y) = (near(0, column), near(1, column));
        assert_eq!(
            a.light_at(&sample, &all, x),
            b.light_at(&sample, &plain, x),
            "the plain row {column} stays"
        );
        let changed = (a.light_at(&sample, &all, y) - b.light_at(&sample, &plain, y)).abs();
        assert!(
            changed > 0 || column == 4,
            "pictures change row 1, column {column}"
        );
    }
    // The plain row gives back more light from left to right.
    let lights: Vec<i32> = (0..5)
        .map(|c| {
            a.light_at(
                &sample,
                &all,
                materials::place(0, c) + Vec3::new(0.0, 0.1, 0.3),
            )
        })
        .collect();
    assert!(lights.windows(2).all(|w| w[0] < w[1]), "{lights:?}");
    // A normal map makes a white sphere uneven: more change between neighbours. Without the
    // lamps, whose cones cross the spheres with edges of their own.
    let bumpy = with(&sample, &[("pictures", false), ("lamps", false)]);
    let b = Shot::new(
        &gpu,
        &sample,
        &with(
            &sample,
            &[("pictures", false), ("normals", false), ("lamps", false)],
        ),
    );
    let c = Shot::new(&gpu, &sample, &bumpy);
    let [x, y] = place(&sample, &bumpy, materials::place(2, 2));
    // Inside the sphere, of a radius of some 11 pixels.
    let around = |s: &Shot| s.roughness(x - 5..x + 5, y - 5..y + 5);
    assert!(
        around(&c) > around(&b) * 1.4,
        "{} {}",
        around(&c),
        around(&b)
    );
}

/// Materials from straight above the grid, so that each sphere of it is a whole disc.
fn grid_from_above(state: &State, time: f32) -> kepler_render_samples::Scene {
    let mut scene = (samples::find("materials").unwrap().scene)(state, time);
    let middle = materials::place(5, 2);
    scene.views[0].eye = middle + Vec3::new(0.0, 7.0, 0.01);
    scene.views[0].target = middle;
    scene
}

#[test]
fn materials_smooth_spheres_have_a_small_bright_shine_and_lamps_light_the_grid() {
    let Some(gpu) = gpu() else { return };
    let mut sample = samples::find("materials").unwrap();
    sample.scene = grid_from_above;
    let dark = with(&sample, &[("lamps", false)]);
    let shot = Shot::new(&gpu, &sample, &dark);
    // The sun's shine on a smooth sphere is small and bright, on a rough one spread and dim: the
    // brightest pixel of each tells them apart, on metal and on plastic.
    let brightest = |row, column| {
        let [x, y] = place(&sample, &dark, materials::place(row, column));
        let mut most = 0;
        for y in y - 6..=y + 6 {
            for x in x - 6..=x + 6 {
                most = most.max(shot.light(x, y));
            }
        }
        most
    };
    for row in [4, 6] {
        let (rough, smooth) = (brightest(row, 0), brightest(row, 4));
        assert!(smooth > rough + 60, "row {row}: {smooth} {rough}");
    }
    // The bulb lights the spheres under it.
    let lit = Shot::new(&gpu, &sample, &with(&sample, &[]));
    let bulb = materials::lamps(sample.key_time)[0].at;
    let under = Vec3::new(bulb.x, 0.0, bulb.z);
    let (before, after) = (
        shot.light_at(&sample, &dark, under),
        lit.light_at(&sample, &dark, under),
    );
    assert!(after > before + 30, "{before} {after}");
}

/// The split of probes: on the left of the line the picture without the probe, on the right with
/// it. Smooth metal spheres show the room only with it: there are its coloured panels, without
/// it only the sky and the ground.
#[test]
fn the_split_of_probes_shows_the_room_in_the_spheres_on_the_right_only() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("materials").unwrap();
    let with_probe = with(&sample, &[("lamps", false)]);
    let without = with(&sample, &[("lamps", false), ("probes", false)]);
    let mut split = with(&sample, &[("lamps", false), ("compare_probes", true)]);
    split.split_at = 0.6;
    let (s, left, right) = (
        Shot::new(&gpu, &sample, &split),
        Shot::new(&gpu, &sample, &without),
        Shot::new(&gpu, &sample, &with_probe),
    );
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let line = w * 6 / 10;
    let close = |p: &Shot, q: &Shot, xs: std::ops::Range<usize>| {
        (p.mean(xs.clone(), 0..h) - q.mean(xs, 0..h)).abs() < 3.0
    };
    assert!(close(&s, &left, 0..line - 2), "the left is without");
    assert!(close(&s, &right, line + 2..w), "the right is with");
    // The smoothest metal sphere, on the right, reflects the room.
    let metal = materials::place(materials::PICTURE_ROWS + 2, 4);
    let [x, y] = place(&sample, &with_probe, metal);
    assert!(x > line);
    let mut changed = 0;
    for dy in 0..9 {
        for dx in 0..9 {
            let (a, b) = (
                right.pixel(x + dx - 4, y + dy - 4),
                left.pixel(x + dx - 4, y + dy - 4),
            );
            changed += (0..3).map(|c| (a[c] - b[c]).abs()).sum::<i32>();
        }
    }
    assert!(changed > 81 * 30, "{changed}");
}

#[test]
fn the_split_shows_the_picture_without_the_stage_on_the_left_and_with_it_on_the_right() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("materials").unwrap();
    let on = with(&sample, &[]);
    let off = with(&sample, &[("tone_map", false)]);
    let mut split = on.clone();
    split.next_split(&sample);
    assert_eq!(split.split, Some("tone_map"));
    let (s, left, right) = (
        Shot::new(&gpu, &sample, &split),
        Shot::new(&gpu, &sample, &off),
        Shot::new(&gpu, &sample, &on),
    );
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let close = |p: &Shot, q: &Shot, xs: std::ops::Range<usize>| {
        (p.mean(xs.clone(), 0..h) - q.mean(xs, 0..h)).abs() < 3.0
    };
    assert!(close(&s, &left, 0..w / 2 - 4), "the left half is without");
    assert!(close(&s, &right, w / 2 + 4..w), "the right half is with");
    assert!(!close(&left, &right, 0..w), "the stage changes the picture");
    // The line between them, white, also where FXAA after it smooths its sides.
    let line = (0..h).filter(|&y| s.light(w / 2, y).max(s.light(w / 2 - 1, y)) > 3 * 230);
    assert_eq!(line.count(), h);
}

#[test]
fn occlusion_darkens_under_the_table_and_shows_its_buffer() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("occlusion").unwrap();
    let on = with(&sample, &[]);
    let off = with(&sample, &[("gtao", false)]);
    let buffer = with(&sample, &[("buffer", true)]);
    let (a, b, c) = (
        Shot::new(&gpu, &sample, &on),
        Shot::new(&gpu, &sample, &off),
        Shot::new(&gpu, &sample, &buffer),
    );
    let under = Vec3::new(-0.7, 0.0, 0.0);
    let open = Vec3::new(2.4, 0.0, -1.0);
    let (with, without) = (
        a.light_at(&sample, &on, under),
        b.light_at(&sample, &off, under),
    );
    // Less than before #496, when the stage made all of the floor about 5% darker: with its few
    // steps, GTAO finds the horizon of the table a little low.
    assert!(with + 8 < without, "under the table: {with} {without}");
    let (with, without) = (
        a.light_at(&sample, &on, open),
        b.light_at(&sample, &off, open),
    );
    assert!(with + 6 > without, "the open floor: {with} {without}");
    // The buffer is grey: white where the sky is open, darker under the table.
    let [r, g, bl] = c.pixel(160, 90);
    assert!((r - g).abs() < 3 && (g - bl).abs() < 3, "{r} {g} {bl}");
    let (dark, light) = (
        c.light_at(&sample, &buffer, under),
        c.light_at(&sample, &buffer, open),
    );
    assert!(dark + 25 < light, "{dark} {light}");
}

#[test]
fn bloom_spreads_the_light_of_a_lamp() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("bloom").unwrap();
    let on = with(&sample, &[]);
    let off = with(&sample, &[("bloom", false)]);
    let (a, b) = (
        Shot::new(&gpu, &sample, &on),
        Shot::new(&gpu, &sample, &off),
    );
    let beside = Vec3::new(3.6 - 0.45, 2.6, 0.4);
    let (with, without) = (
        a.light_at(&sample, &on, beside),
        b.light_at(&sample, &off, beside),
    );
    assert!(with > without + 5, "beside the lamp: {with} {without}");
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    assert!(
        a.mean(0..w, 0..h) > b.mean(0..w, 0..h) + 1.0,
        "bloom adds light"
    );
}

#[test]
fn sparks_light_the_air_above_the_grinder_only() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("particles").unwrap();
    let on = with(&sample, &[]);
    let off = with(&sample, &[("sparks", false)]);
    let (a, b) = (
        Shot::new(&gpu, &sample, &on),
        Shot::new(&gpu, &sample, &off),
    );
    let above = Vec3::new(0.0, 0.5, 0.0);
    let (with, without) = (
        a.light_at(&sample, &on, above),
        b.light_at(&sample, &off, above),
    );
    assert!(with > without + 60, "above the grinder: {with} {without}");
    let away = Vec3::new(2.0, 0.0, 2.0);
    let (with, without) = (
        a.light_at(&sample, &on, away),
        b.light_at(&sample, &off, away),
    );
    assert_eq!(with, without, "far from the sparks");
}

#[test]
fn fxaa_smooths_the_edges_and_the_inset_shows_big_pixels() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("antialiasing").unwrap();
    let on = with(&sample, &[("inset", false)]);
    let off = with(&sample, &[("inset", false), ("fxaa", false)]);
    let (a, b) = (
        Shot::new(&gpu, &sample, &on),
        Shot::new(&gpu, &sample, &off),
    );
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let (smooth, steps) = (
        a.roughness(0..w - 1, 0..h - 1),
        b.roughness(0..w - 1, 0..h - 1),
    );
    assert!(smooth < steps * 0.97, "{smooth} {steps}");

    // In the inset each pixel of the picture is a square of 6 by 6.
    let inset = with(&sample, &[]);
    let c = Shot::new(&gpu, &sample, &inset);
    let side = (0.4 * h as f32) as usize;
    let (left, top) = (w - side - 12, 12);
    let mut same = 0;
    let mut pairs = 0;
    for y in top + 3..top + side - 3 {
        for x in left + 3..left + side - 3 {
            pairs += 1;
            same += usize::from(c.pixel(x, y) == c.pixel(x + 1, y));
        }
    }
    assert!(same * 10 > pairs * 7, "{same} of {pairs}");
}

#[test]
fn outlines_and_the_vignette_from_data_change_the_picture_where_they_should() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("custom").unwrap();
    let all = with(&sample, &[]);
    let none = with(&sample, &[("outline", false), ("vignette", false)]);
    let vignette = with(&sample, &[("outline", false)]);
    let (a, b, v) = (
        Shot::new(&gpu, &sample, &all),
        Shot::new(&gpu, &sample, &none),
        Shot::new(&gpu, &sample, &vignette),
    );
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    // Corners darker, the middle the same.
    let corner = |s: &Shot| s.mean(0..20, h - 20..h);
    let middle = |s: &Shot| s.mean(w / 2 - 10..w / 2 + 10, h / 2 - 10..h / 2 + 10);
    assert!(
        corner(&v) < corner(&b) * 0.9,
        "{} {}",
        corner(&v),
        corner(&b)
    );
    assert!((middle(&v) - middle(&b)).abs() < 3.0);
    // Lines: a few pixels much darker, at the edges of things, not everywhere.
    let mut darker = 0;
    for y in 0..h {
        for x in 0..w {
            darker += usize::from(a.light(x, y) + 90 < v.light(x, y));
        }
    }
    let share = darker as f64 / (w * h) as f64;
    assert!((0.005..0.2).contains(&share), "{share}");
}

#[test]
fn two_views_see_the_room_from_two_places() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("multiview").unwrap();
    let stereo = with(&sample, &[]);
    let apart = with(&sample, &[("stereo", false)]);
    let (a, b) = (
        Shot::new(&gpu, &sample, &stereo),
        Shot::new(&gpu, &sample, &apart),
    );
    let (w, h) = (SIZE[0] as usize, SIZE[1] as usize);
    let half = |s: &Shot, right: bool| {
        let x0 = if right { w / 2 } else { 0 };
        s.mean(x0..x0 + w / 2, 0..h)
    };
    // The eyes see nearly the same, the camera from above something else.
    let eyes = (half(&a, false) - half(&a, true)).abs();
    let above = (half(&b, false) - half(&b, true)).abs();
    assert!(eyes < above, "{eyes} {above}");
    assert!(
        (half(&a, false) - half(&b, false)).abs() < 3.0,
        "the left view stays"
    );
    let differ = (0..h)
        .step_by(4)
        .filter(|&y| a.pixel(w / 4, y) != a.pixel(w / 4 + w / 2, y))
        .count();
    assert!(differ > 0, "the eyes are apart");
}

/// Each area light of `lighting` lights the floor where it shines, and the panel, lit on its
/// front, leaves the floor behind it dark but for the bloom of what is in front.
#[test]
fn lighting_area_lights_light_the_square_where_they_face() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("lighting").unwrap();
    let alone = [("lamps", false), ("spots", false), ("moon", false)];
    let on = with(&sample, &alone);
    let off = with(&sample, &[alone.as_slice(), &[("areas", false)]].concat());
    let (lit, dark) = (
        Shot::new(&gpu, &sample, &on),
        Shot::new(&gpu, &sample, &off),
    );
    // In front of the panel, under the disc and beside the tube.
    let mut gains = vec![];
    for p in [
        Vec3::new(1.5, 0.0, -11.0),
        Vec3::new(-5.0, 0.0, -2.0),
        Vec3::new(5.0, 0.0, -4.5),
    ] {
        let (with, without) = (
            lit.light_at(&sample, &on, p),
            dark.light_at(&sample, &off, p),
        );
        assert!(with > without + 60, "{p:?}: {with} against {without}");
        gains.push(with - without);
    }
    let behind = Vec3::new(0.0, 0.0, -14.8);
    let (with, without) = (
        lit.light_at(&sample, &on, behind),
        dark.light_at(&sample, &off, behind),
    );
    assert!(
        (with - without) * 4 < gains[0],
        "{with} against {without}, and {gains:?} in front"
    );
}

/// Culling hides only what the houses hide: the street looks the same with it and without it,
/// to the last bit.
#[test]
fn the_street_looks_the_same_with_culling_and_without() {
    let Some(gpu) = gpu() else { return };
    let sample = samples::find("street").unwrap();
    let on = Shot::new(&gpu, &sample, &with(&sample, &[]));
    let off = Shot::new(&gpu, &sample, &with(&sample, &[("culling", false)]));
    let differ = on
        .rgba
        .iter()
        .zip(&off.rgba)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(differ, 0);
}
