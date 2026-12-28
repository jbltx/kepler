//! Where a goblin's speech bubble is, tick by tick, to check that it stays over the goblin. The
//! native player and the web page compute the same numbers. No graphics card is needed: the painter
//! lays out the bubble on the CPU.

use crate::{
    Result,
    arena::ArenaShow,
    follow::{Follow, UP},
    player::Player,
    show::Controls,
};
use kepler_arena::{DOCUMENTS, Decision, Input, Setup};
use kepler_math::Vec3;
use kepler_ui::Painter;
use std::{sync::Arc, time::Duration};

/// As a picture of `kepler-player --frames`.
pub const SIZE: [u32; 2] = [1920, 1080];
pub const SCALE: f32 = 1.5;
/// What goblin-1 says. Markup and a value of a screen, which must show as they are.
pub const WORDS: &str = "<b>Who goes there?</b> {health}";
const GOBLIN: &str = "goblin-1";
/// How many numbers each tick has, see [`track`].
pub const NUMBERS: usize = 8;

/// For each tick of a run where goblin-1 walks about and talks: where the bottom middle of its
/// bubble should be, from the goblin's place in the state and the camera alone, then where the
/// painter put the bubble: left, top, right and bottom, then the opacity and 1 if the edges of the
/// frame moved it. All in pixels of a frame of [`SIZE`]. `NaN`s if there is no bubble.
pub fn track(ticks: u64) -> Result<Vec<f32>> {
    let setup = Arc::new(Setup::from_texts(&DOCUMENTS)?);
    let mut controls = Follow::new(&setup);
    let mut player = Player::new(ArenaShow::new(setup));
    let mut painter = Painter::new();
    let mut numbers = vec![];
    for tick in 0..ticks {
        let mut inputs = vec![];
        if tick % 200 == 0 {
            inputs.push(Input::Say {
                character: GOBLIN.into(),
                words: WORDS.into(),
            });
        }
        // Back and forth across the picture.
        if tick % 90 == 0 {
            let side = if tick % 180 == 0 { -1.0 } else { 1.0 };
            inputs.push(Input::Decide {
                character: GOBLIN.into(),
                decision: Decision::Walk([side, -0.3]),
            });
        }
        player.input(inputs);
        player.step()?;
        let picture = player.picture();
        if let Some(focus) = picture.focus {
            controls.follow(focus, Duration::from_secs(1) / 60);
        }
        let view = controls.view();
        let goblin = player.game().actors().find(|a| a.name == Some(GOBLIN));
        let middle = goblin
            .and_then(|g| g.position)
            .ok_or("goblin-1 stands nowhere")?;
        let want = project(&view, middle + UP * crate::arena::TAGS);
        let bubble = picture.tags.iter().position(|tag| {
            matches!(&tag.shown.content, kepler_ui::ShownContent::Text { text, .. } if text == WORDS)
        });
        let placed = painter.place_tags(&picture.tags, &view, &picture.things, SIZE, SCALE);
        let lift = crate::arena::ABOVE_NAME * SCALE;
        numbers.extend([want[0], want[1] - lift]);
        match bubble.and_then(|i| placed[i]) {
            Some(placed) => {
                numbers.extend(placed.rect);
                numbers.extend([placed.opacity, f32::from(u8::from(placed.clamped))]);
            }
            None => numbers.extend([f32::NAN; NUMBERS - 2]),
        }
    }
    Ok(numbers)
}

/// Where a point of the world is on the frame, in pixels. As the renderer's shader does it, so
/// apart from the code that places tags.
fn project(view: &kepler_render::View, point: Vec3) -> [f32; 2] {
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    let [width, height] = SIZE.map(|side| side as f32);
    let m = view.matrix(width / height);
    let p = [point.x, point.y, point.z, 1.0];
    let row = |r: usize| (0..4).map(|c| m[c][r] * p[c]).sum::<f32>();
    let w = row(3);
    [
        (row(0) / w * 0.5 + 0.5) * width,
        (0.5 - row(1) / w * 0.5) * height,
    ]
}

/// How far the bubble's bottom middle is from where it should be, at most, in pixels, and at how
/// many ticks there was a bubble. Each tick is one where it isn't clamped and it is opaque.
///
/// # Errors
/// If a tick has no bubble, or is clamped.
#[cfg(not(target_arch = "wasm32"))]
pub fn worst(numbers: &[f32]) -> std::result::Result<(f32, usize), String> {
    let mut worst = 0.0_f32;
    for (tick, n) in numbers.chunks(NUMBERS).enumerate() {
        let [x, y, left, _, right, bottom, opacity, clamped] = n.try_into().expect("8 numbers");
        if left.is_nan() {
            return Err(format!("no bubble at tick {tick}"));
        }
        if clamped != 0.0 || opacity != 1.0 {
            return Err(format!("the bubble isn't free at tick {tick}: {n:?}"));
        }
        worst = worst
            .max(((left + right) / 2.0 - x).abs())
            .max((bottom - y).abs());
    }
    Ok((worst, numbers.len() / NUMBERS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bubble_stays_over_the_goblin_while_it_walks() {
        let numbers = track(400).unwrap();
        let (worst, ticks) = worst(&numbers).unwrap();
        assert_eq!(ticks, 400);
        assert!(worst < 0.01, "{worst} pixels off");
        // The goblin went far enough across the picture for that to mean something.
        let xs: Vec<f32> = numbers.chunks(NUMBERS).map(|n| n[0]).collect();
        let (low, high) = xs
            .iter()
            .fold((f32::MAX, f32::MIN), |(l, h), x| (l.min(*x), h.max(*x)));
        assert!(high - low > 200.0, "{low} {high}");
        // A bubble for long words, not a dot.
        let first = &numbers[..NUMBERS];
        assert!(first[4] - first[2] > 150.0, "{first:?}");
    }

    #[test]
    fn a_bubble_that_drifts_is_found() {
        let mut numbers = track(3).unwrap();
        numbers[NUMBERS + 2] += 3.0;
        numbers[NUMBERS + 4] += 3.0;
        assert!(worst(&numbers).unwrap().0 >= 3.0);
        numbers[2] = f32::NAN;
        assert!(worst(&numbers).is_err());
    }

    /// Arena drawn with the graphics card, as `kepler-player --frames` draws it: the goblin's words
    /// are a white bubble at the place that [`track`] gives. A machine without one skips this.
    #[test]
    fn the_goblins_words_are_drawn_above_it() {
        use crate::hud::{self, Hud};
        use kepler_render::{Canvas, Gpu, Renderer};
        use std::io::Write;

        let gpu = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => gpu,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
                return;
            }
        };
        const TICKS: u64 = 30;
        let numbers = track(TICKS).unwrap();
        let last = &numbers[numbers.len() - NUMBERS..];
        let rect = [last[2], last[3], last[4], last[5]];

        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut controls = Follow::new(&setup);
        let mut player = Player::new(ArenaShow::new(setup));
        let canvas = Canvas::new(&gpu, SIZE);
        let mut renderer = Renderer::new(&gpu, Canvas::FORMAT);
        let mut hud = Hud::new(&gpu, Canvas::FORMAT, vec![]);
        // White pixels in the bubble's place, with and without the tags.
        let mut white = |player: &Player<ArenaShow>, controls: &Follow, with_tags: bool| {
            let picture = player.picture();
            let frame = canvas.frame();
            let view = controls.view();
            let (things, signs) = (&picture.things, &picture.signs);
            renderer.draw_with_figures(&gpu, &frame, &view, things, signs, &picture.figures);
            let tags = if with_tags { &picture.tags[..] } else { &[] };
            let world = hud::World {
                tags,
                view: &view,
                occluders: things,
            };
            hud.draw(&gpu, &frame, &world, &kepler_ui::Values::default(), SCALE);
            let pixels = canvas.read(&gpu).unwrap();
            let width = SIZE[0] as usize;
            let (mut inside, mut found) = (0, None::<[usize; 4]>);
            for (i, p) in pixels.chunks(4).enumerate() {
                let (x, y) = (i % width, i / width);
                #[allow(clippy::cast_precision_loss)]
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let near = fx > rect[0] - 4.0
                    && fx < rect[2] + 4.0
                    && fy > rect[1] - 4.0
                    && fy < rect[3] + 4.0;
                if near && p[0] == 255 && p[1] == 255 && p[2] == 255 {
                    inside += 1;
                    let f = found.get_or_insert([x, y, x, y]);
                    *f = [f[0].min(x), f[1].min(y), f[2].max(x), f[3].max(y)];
                }
            }
            (inside, found)
        };
        for tick in 0..TICKS {
            let mut inputs = vec![];
            if tick == 0 {
                inputs.push(Input::Say {
                    character: GOBLIN.into(),
                    words: WORDS.into(),
                });
                inputs.push(Input::Decide {
                    character: GOBLIN.into(),
                    decision: Decision::Walk([-1.0, -0.3]),
                });
            }
            player.input(inputs);
            player.step().unwrap();
            if let Some(focus) = player.picture().focus {
                controls.follow(focus, Duration::from_secs(1) / 60);
            }
        }
        let (without, _) = white(&player, &controls, false);
        let (with, found) = white(&player, &controls, true);
        let area = (rect[2] - rect[0]) * (rect[3] - rect[1]);
        #[allow(clippy::cast_precision_loss)]
        let share = with as f32 / area;
        assert!(share > 0.6, "{with} white pixels of {area}");
        assert!(
            without * 10 < with,
            "{without} white pixels without the bubble"
        );
        let [left, top, right, bottom] = found.unwrap();
        #[allow(clippy::cast_precision_loss)]
        let [left, top, right, bottom] = [left, top, right + 1, bottom + 1].map(|v| v as f32);
        for (got, want) in [left, top, right, bottom].into_iter().zip(rect) {
            assert!(
                (got - want).abs() <= 1.5,
                "{:?} {rect:?}",
                [left, top, right, bottom]
            );
        }
        let middle = (left + right) / 2.0;
        assert!((middle - last[0]).abs() <= 1.0, "{middle} {last:?}");
        assert!((bottom - last[1]).abs() <= 1.5, "{bottom} {last:?}");
    }
}
