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
    let all = with(&sample, &[]);
    let plain = with(&sample, &[("pictures", false), ("normals", false)]);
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
    // A normal map makes a white sphere uneven: more change between neighbours.
    let bumpy = with(&sample, &[("pictures", false)]);
    let c = Shot::new(&gpu, &sample, &bumpy);
    let [x, y] = place(&sample, &bumpy, materials::place(2, 2));
    let around = |s: &Shot| s.roughness(x - 8..x + 8, y - 8..y + 8);
    assert!(
        around(&c) > around(&b) * 1.4,
        "{} {}",
        around(&c),
        around(&b)
    );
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
