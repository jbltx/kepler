//! Where a goblin's speech bubble is, tick by tick, to check that it stays over the goblin. The
//! native player and the web page compute the same numbers. No graphics card is needed: the painter
//! lays out the bubble on the CPU.

use crate::{
    Result,
    arena::ArenaShow,
    follow::{Follow, UP},
    player::{Picture, Player},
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
        let picture = step(&mut player, &mut controls, tick)?;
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

/// What goblin-1 is told at `tick`: to talk every 200 ticks, and to walk back and forth across the
/// picture.
fn inputs(tick: u64) -> Vec<Input> {
    let mut inputs = vec![];
    if tick.is_multiple_of(200) {
        inputs.push(Input::Say {
            character: GOBLIN.into(),
            words: WORDS.into(),
        });
    }
    if tick.is_multiple_of(90) {
        let side = if tick.is_multiple_of(180) { -1.0 } else { 1.0 };
        inputs.push(Input::Decide {
            character: GOBLIN.into(),
            decision: Decision::Walk([side, -0.3]),
        });
    }
    inputs
}

/// One tick of the run of [`track`], with the camera following as in a window at 60 Hz.
fn step(player: &mut Player<ArenaShow>, controls: &mut Follow, tick: u64) -> Result<Picture> {
    player.input(inputs(tick));
    player.step()?;
    let picture = player.picture();
    if let Some(focus) = picture.focus {
        controls.follow(focus, Duration::from_secs(1) / 60);
    }
    Ok(picture)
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
    use crate::hud::{self, Hud};
    use kepler_render::{Canvas, Gpu, Renderer};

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
        numbers[NUMBERS + 1] -= 5.0;
        assert!(worst(&numbers).unwrap().0 >= 5.0);
        numbers[2] = f32::NAN;
        assert!(worst(&numbers).unwrap_err().contains("tick 0"));
    }

    #[test]
    fn a_bubble_that_the_frame_moves_or_that_fades_is_refused() {
        let numbers = track(2).unwrap();
        for (i, value) in [(NUMBERS - 1, 1.0), (NUMBERS - 2, 0.5)] {
            let mut numbers = numbers.clone();
            numbers[NUMBERS + i] = value;
            let error = worst(&numbers).unwrap_err();
            assert!(error.contains("isn't free at tick 1"), "{error}");
        }
    }

    #[test]
    fn the_goblin_talks_and_walks_back_and_forth() {
        let say = |tick| {
            inputs(tick)
                .iter()
                .any(|i| matches!(i, Input::Say { words, .. } if words == WORDS))
        };
        let walk = |tick| {
            inputs(tick).iter().find_map(|i| match i {
                Input::Decide {
                    decision: Decision::Walk(to),
                    ..
                } => Some(*to),
                _ => None,
            })
        };
        assert!(say(0) && say(200) && !say(1) && !say(90));
        assert_eq!(walk(0), Some([-1.0, -0.3]));
        assert_eq!(walk(90), Some([1.0, -0.3]));
        assert_eq!(walk(180), Some([-1.0, -0.3]));
        assert_eq!(walk(1), None);
        assert!(inputs(7).is_empty());
    }

    #[test]
    fn markup_shows_as_it_is_in_the_bubble() {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut controls = Follow::new(&setup);
        let mut player = Player::new(ArenaShow::new(setup));
        let picture = step(&mut player, &mut controls, 0).unwrap();
        let texts: Vec<&str> = picture
            .tags
            .iter()
            .filter_map(|tag| match &tag.shown.content {
                kepler_ui::ShownContent::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&WORDS), "{texts:?}");
        assert!(texts.contains(&GOBLIN), "{texts:?}");
    }

    /// The opaque white pixels of `pixels`, a picture `width` wide, within 4 pixels of `rect`:
    /// how many, and the rect around them.
    fn white(pixels: &[u8], width: usize, rect: [f32; 4]) -> (usize, Option<[usize; 4]>) {
        let (mut inside, mut found) = (0, None::<[usize; 4]>);
        for (i, p) in pixels.chunks(4).enumerate() {
            let (x, y) = (i % width, i / width);
            #[allow(clippy::cast_precision_loss)]
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let near = fx > rect[0] - 4.0
                && fx < rect[2] + 4.0
                && fy > rect[1] - 4.0
                && fy < rect[3] + 4.0;
            if near && p[..3] == [255; 3] {
                inside += 1;
                let f = found.get_or_insert([x, y, x, y]);
                *f = [f[0].min(x), f[1].min(y), f[2].max(x), f[3].max(y)];
            }
        }
        (inside, found)
    }

    /// Whether the white pixels drawn `with` and `without` the tags make the bubble that `last`,
    /// the numbers of [`track`] for the tick drawn, says.
    fn drawn_as_placed(
        with: (usize, Option<[usize; 4]>),
        without: usize,
        last: &[f32],
    ) -> std::result::Result<(), String> {
        let rect = [last[2], last[3], last[4], last[5]];
        let area = (rect[2] - rect[0]) * (rect[3] - rect[1]);
        #[allow(clippy::cast_precision_loss)]
        let share = with.0 as f32 / area;
        if share <= 0.6 {
            return Err(format!("{} white pixels of {area}", with.0));
        }
        if without * 10 >= with.0 {
            return Err(format!("{without} white pixels without the bubble"));
        }
        let [left, top, right, bottom] = with.1.ok_or("no white")?;
        #[allow(clippy::cast_precision_loss)]
        let got = [left, top, right + 1, bottom + 1].map(|v| v as f32);
        if got
            .iter()
            .zip(rect)
            .any(|(got, want)| (got - want).abs() > 1.5)
        {
            return Err(format!("drawn at {got:?}, placed at {rect:?}"));
        }
        let middle = (got[0] + got[2]) / 2.0;
        if (middle - last[0]).abs() > 1.0 || (got[3] - last[1]).abs() > 1.5 {
            return Err(format!("{got:?} isn't over the goblin: {last:?}"));
        }
        Ok(())
    }

    /// A picture `size` wide and high, black, with a white rect from `from` to `to`, not included.
    fn picture(size: [usize; 2], from: [usize; 2], to: [usize; 2]) -> Vec<u8> {
        let mut pixels = vec![0; size[0] * size[1] * 4];
        for y in from[1]..to[1] {
            for x in from[0]..to[0] {
                let i = (y * size[0] + x) * 4;
                pixels[i..i + 4].copy_from_slice(&[255; 4]);
            }
        }
        pixels
    }

    #[test]
    fn white_pixels_are_found_near_the_rect_only() {
        let pixels = picture([40, 30], [10, 5], [20, 15]);
        let (count, found) = white(&pixels, 40, [10.0, 5.0, 20.0, 15.0]);
        assert_eq!((count, found), (100, Some([10, 5, 19, 14])));
        // Further than 4 pixels away, it isn't the bubble.
        assert_eq!(white(&pixels, 40, [26.0, 5.0, 36.0, 15.0]), (0, None));
        let (count, _) = white(&pixels, 40, [22.0, 5.0, 32.0, 15.0]);
        assert!(count > 0 && count < 100, "{count}");
        // Grey isn't white.
        let grey = vec![200; 40 * 30 * 4];
        assert_eq!(white(&grey, 40, [0.0, 0.0, 40.0, 30.0]), (0, None));
    }

    #[test]
    fn a_bubble_drawn_elsewhere_or_not_at_all_is_found() {
        // Placed from (10, 5) to (20, 15), and the goblin's point at its bottom middle.
        let last = [15.0, 15.0, 10.0, 5.0, 20.0, 15.0, 1.0, 0.0];
        let size = [40, 30];
        let at = |from, to| white(&picture(size, from, to), 40, [10.0, 5.0, 20.0, 15.0]);
        assert_eq!(drawn_as_placed(at([10, 5], [20, 15]), 0, &last), Ok(()));
        // Off by 2 pixels.
        let error = drawn_as_placed(at([12, 5], [22, 15]), 0, &last).unwrap_err();
        assert!(error.contains("drawn at"), "{error}");
        // Too little of it.
        let error = drawn_as_placed(at([10, 5], [20, 9]), 0, &last).unwrap_err();
        assert!(error.contains("white pixels of"), "{error}");
        // As white without the tags: it's something else.
        let error = drawn_as_placed(at([10, 5], [20, 15]), 50, &last).unwrap_err();
        assert!(error.contains("without the bubble"), "{error}");
        assert!(drawn_as_placed((90, None), 0, &last).is_err());
        // Where it was placed, but not over the goblin.
        let away = [18.0, 15.0, 10.0, 5.0, 20.0, 15.0, 1.0, 0.0];
        let error = drawn_as_placed(at([10, 5], [20, 15]), 0, &away).unwrap_err();
        assert!(error.contains("isn't over the goblin"), "{error}");
    }

    /// Plays the run of [`track`] for `ticks`, then draws arena as `kepler-player --frames` does,
    /// with and without the tags, and reads the bubble's white pixels back.
    fn draw(gpu: &Gpu, ticks: u64, rect: [f32; 4]) -> ((usize, Option<[usize; 4]>), usize) {
        let setup = Arc::new(Setup::from_texts(&DOCUMENTS).unwrap());
        let mut controls = Follow::new(&setup);
        let mut player = Player::new(ArenaShow::new(setup));
        let mut picture = None;
        for tick in 0..ticks {
            picture = Some(step(&mut player, &mut controls, tick).unwrap());
        }
        let picture = picture.expect("a tick");
        let canvas = Canvas::new(gpu, SIZE);
        let mut renderer = Renderer::new(gpu, Canvas::FORMAT);
        let mut hud = Hud::new(gpu, Canvas::FORMAT, vec![]);
        let view = controls.view();
        let mut white_pixels = |tags: &[kepler_ui::Tag]| {
            let frame = canvas.frame();
            let (things, signs) = (&picture.things, &picture.signs);
            renderer.draw_with_figures(gpu, &frame, &view, things, signs, &picture.figures);
            let world = hud::World {
                tags,
                view: &view,
                occluders: things,
            };
            hud.draw(gpu, &frame, &world, &kepler_ui::Values::default(), SCALE);
            white(&canvas.read(gpu).unwrap(), SIZE[0] as usize, rect)
        };
        let (without, _) = white_pixels(&[]);
        (white_pixels(&picture.tags), without)
    }

    /// The numbers of the last of `ticks` ticks of [`track`], and the bubble's rect then.
    fn last(ticks: u64) -> (Vec<f32>, [f32; 4]) {
        let numbers = track(ticks).unwrap();
        let last = numbers[numbers.len() - NUMBERS..].to_vec();
        let rect = [last[2], last[3], last[4], last[5]];
        (last, rect)
    }

    /// On a device that draws nothing, so with no white at all. wgpu still checks each call.
    #[test]
    fn the_bubble_is_drawn_without_errors() {
        let (last, rect) = last(3);
        let (with, without) = draw(&Gpu::noop(), 3, rect);
        assert_eq!((with, without), ((0, None), 0));
        assert!(drawn_as_placed(with, without, &last).is_err());
    }

    /// With the graphics card: the goblin's words are a white bubble at the place that [`track`]
    /// gives. A machine without one skips this.
    #[test]
    fn the_goblins_words_are_drawn_above_it() {
        use std::io::Write;

        let gpu = match pollster::block_on(Gpu::new()) {
            Ok(gpu) => gpu,
            Err(e) => {
                let _ = writeln!(std::io::stderr(), "SKIPPED a test that draws: {e}");
                return;
            }
        };
        const TICKS: u64 = 30;
        let (last, rect) = last(TICKS);
        let (with, without) = draw(&gpu, TICKS, rect);
        drawn_as_placed(with, without, &last).unwrap();
    }
}
