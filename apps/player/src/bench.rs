//! How long a frame of a game takes on the graphics card: the scene alone, with each post stage
//! alone, and with all of them, against the budget of each stage. `kepler-player --bench <project>`
//! measures it natively, and `node apps/player/web/run.mjs bench` in a browser.

use crate::{
    Result,
    look::Look,
    player::{Picture, Player},
    show::{Controls, Show},
    window,
};
use kepler_render::post::{Passes, Stages};
use kepler_render::{Canvas, Gpu, Renderer, View};
use std::fmt::Write;

/// As a full HD screen.
pub const SIZE: [u32; 2] = [1920, 1080];
/// A frame at 60 Hz has 16.7 ms. The scene and its post effects get half of it, so that the game,
/// the browser and a slower machine than the one that measures have the rest.
pub const FRAME_BUDGET: f64 = 8.0;
/// Frames in a row for each measurement, and measurements of each case. The fastest counts, as
/// the others had something else on the machine in their way.
pub const FRAMES: u32 = 60;
pub const TRIES: u32 = 10;
/// Seconds of drawing before measuring.
pub const WARM_UP: f64 = 2.0;

/// What a frame draws in one measurement.
pub struct Case {
    pub name: String,
    pub passes: Option<Passes>,
    /// Milliseconds over the scene alone, from the stage's `stage.toml`.
    pub budget: Option<f64>,
}

/// The cases of the sample that the web page measures until it loads a project (#948).
///
/// # Errors
/// See [`cases_of`].
#[cfg(target_arch = "wasm32")]
pub fn cases() -> Result<Vec<Case>> {
    cases_of(&crate::arena::look())
}

/// The scene, and each stage of the game's `post.toml` alone and all of them, if it has any.
///
/// # Errors
/// If `post.toml` or a stage is wrong, or a stage has no budget.
pub fn cases_of(look: &Look) -> Result<Vec<Case>> {
    let stages = look.stages();
    let mut cases = vec![Case {
        name: "scene".into(),
        passes: None,
        budget: None,
    }];
    let mut total = 0.0;
    for (name, given) in Stages::list(look.config())? {
        let mut passes = Passes::default();
        stages.add(&mut passes, &name, &given)?;
        let budget = f64::from(stages.budget(&name)?);
        total += budget;
        cases.push(Case {
            name,
            passes: Some(passes),
            budget: Some(budget),
        });
    }
    // A game without post effects has only the scene to measure.
    if cases.len() == 1 {
        return Ok(cases);
    }
    cases.push(Case {
        name: "all".into(),
        passes: Some(look.passes()?),
        budget: Some(total),
    });
    Ok(cases)
}

/// A game after a few seconds, drawn again and again.
pub struct Bench {
    canvas: Canvas,
    renderer: Renderer,
    picture: Picture,
    view: View,
}

impl Bench {
    /// The sample that the web page measures until it loads a project (#948).
    ///
    /// # Errors
    /// If it doesn't play.
    #[cfg(target_arch = "wasm32")]
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (show, follow) = crate::arena::benched()?;
        Self::played(gpu, show, follow)
    }

    /// `show` after two seconds, seen by `controls` as they follow it.
    ///
    /// # Errors
    /// If the game doesn't play.
    pub fn played<S: Show>(
        gpu: &Gpu,
        show: S,
        mut controls: impl Controls<S::Game>,
    ) -> Result<Self> {
        let mut player = Player::new(show);
        window::arrive(&player, &mut controls);
        for _ in 0..120 {
            player.step()?;
        }
        let picture = player.picture();
        if let Some(focus) = picture.focus {
            controls.follow(focus, std::time::Duration::from_secs(2));
        }
        Ok(Self {
            canvas: Canvas::new(gpu, SIZE),
            renderer: Renderer::new(gpu, Canvas::FORMAT),
            view: controls.view(),
            picture,
        })
    }

    /// # Errors
    /// If the passes are wrong.
    pub fn set(&mut self, gpu: &Gpu, case: &Case) -> Result {
        self.renderer.set_post(gpu, case.passes.as_ref())?;
        Ok(())
    }

    pub fn draw(&mut self, gpu: &Gpu) {
        let p = &self.picture;
        self.renderer.draw_with_figures(
            gpu,
            &self.canvas.frame(),
            &self.view,
            &p.things,
            &p.signs,
            &p.figures,
        );
    }
}

/// A table of the milliseconds of each case, and whether each fits its budget.
pub fn verdict(cases: &[Case], times: &[f64], gpu: &str) -> (String, bool) {
    let scene = times[0];
    let mut fits = true;
    let mut table = format!("{gpu}, {} x {}\n", SIZE[0], SIZE[1]);
    let _ = writeln!(
        table,
        "{:<10} {:>8} {:>8} {:>8}",
        "", "frame", "post", "budget"
    );
    for (case, &time) in cases.iter().zip(times) {
        let (post, budget, over) = match case.budget {
            Some(budget) => {
                let post = time - scene;
                (format!("{post:.2}"), format!("{budget:.2}"), post > budget)
            }
            None => (String::new(), String::new(), false),
        };
        let over = over || time > FRAME_BUDGET;
        fits &= !over;
        let note = if over { "  over budget" } else { "" };
        let _ = writeln!(
            table,
            "{:<10} {time:>8.2} {post:>8} {budget:>8}{note}",
            case.name
        );
    }
    let _ = writeln!(
        table,
        "A frame may take {FRAME_BUDGET:.1} ms. Milliseconds on the graphics card."
    );
    (table, fits)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A game's look with two of kepler-render's stages, each with a budget, and one more.
    fn look() -> Look {
        Look::from_files(&[("post.toml", POST)])
    }

    const POST: &str = "[[stage]]\nuse = \"gtao\"\n\n[[stage]]\nuse = \"bloom\"\n\n\
                        [[stage]]\nuse = \"tone_map\"\n";

    #[test]
    fn each_stage_and_all_of_them_are_measured() {
        let cases = cases_of(&look()).unwrap();
        let names: Vec<_> = cases.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names.first(), Some(&"scene"));
        assert_eq!(names.last(), Some(&"all"));
        assert!(names.contains(&"bloom") && names.contains(&"gtao"));
        let sum: f64 = cases[1..cases.len() - 1]
            .iter()
            .filter_map(|c| c.budget)
            .sum();
        assert!((cases.last().unwrap().budget.unwrap() - sum).abs() < 1e-9);
    }

    #[test]
    fn a_game_without_post_effects_measures_the_scene() {
        let cases = cases_of(&Look::plain()).unwrap();
        let names: Vec<_> = cases.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, ["scene"]);
    }

    #[test]
    fn a_stage_or_a_frame_over_its_budget_fails() {
        let cases = cases_of(&look()).unwrap();
        let n = cases.len();
        let fine = |i: usize| {
            if i == 0 {
                3.0
            } else {
                3.0 + cases[i].budget.unwrap() * 0.5
            }
        };
        let mut times: Vec<f64> = (0..n).map(fine).collect();
        assert!(verdict(&cases, &times, "test").1);
        times[1] = 3.0 + cases[1].budget.unwrap() * 1.5;
        let (table, fits) = verdict(&cases, &times, "test");
        assert!(!fits && table.contains("over budget"), "{table}");
        let mut slow: Vec<f64> = (0..n).map(fine).collect();
        slow[0] = FRAME_BUDGET + 0.1;
        assert!(!verdict(&cases, &slow, "test").1);
    }

    /// Draws each case once, on a device that draws nothing.
    #[test]
    fn every_case_draws() {
        let gpu = Gpu::noop();
        let (show, drive) = crate::drive::neutral();
        let mut bench = Bench::played(&gpu, show, drive).unwrap();
        for case in cases_of(&look()).unwrap() {
            bench.set(&gpu, &case).unwrap();
            bench.draw(&gpu);
        }
    }
}
