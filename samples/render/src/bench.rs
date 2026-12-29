//! How long a frame of each sample takes on the graphics card: the scene alone, each of its stages
//! alone, and all its stages that are on at the start, against the budget of each stage and of a
//! frame.
//! `kepler-render-samples --bench` measures natively, `node samples/render/web/run.mjs bench` in a
//! browser.

use crate::{Drawer, Kind, Sample, State, samples};
use kepler_render::{Canvas, Gpu};
use std::fmt::Write;

/// As a full HD screen.
pub const SIZE: [u32; 2] = [1920, 1080];
/// Half of a frame at 60 Hz, as for arena: the game, the browser and slower machines get the rest.
pub const FRAME_BUDGET: f64 = 8.0;
/// Frames in a row for each measurement, and measurements of each case. The fastest counts.
pub const FRAMES: u32 = 30;
pub const TRIES: u32 = 5;
/// Seconds of drawing before measuring.
pub const WARM_UP: f64 = 1.0;

/// What a frame draws in one measurement.
pub struct Case {
    /// The sample, then what is on, such as `bloom/bloom`.
    pub name: String,
    pub sample: usize,
    pub state: State,
    /// Milliseconds over the scene alone, from the `stage.toml` of each stage that is on.
    pub budget: Option<f64>,
}

/// For each sample, or the one named: the scene, each stage alone, and all its stages that are
/// on at the start.
///
/// # Errors
/// If a sample has no such name, or a stage has no budget.
pub fn cases(only: Option<&str>) -> crate::Result<(Vec<Sample>, Vec<Case>)> {
    let all = match only {
        Some(name) => vec![samples::find(name)?],
        None => samples::all(),
    };
    let mut cases = vec![];
    for (i, sample) in all.iter().enumerate() {
        let start = State::new(sample);
        let mut none = start.clone();
        none.on.values_mut().for_each(|on| *on = false);
        // The scene's own switches stay as they start.
        for t in &sample.toggles {
            if matches!(t.kind, Kind::Scene) {
                none.on.insert(t.id, t.on);
            }
        }
        cases.push(Case {
            name: format!("{}/scene", sample.name),
            sample: i,
            state: none.clone(),
            budget: None,
        });
        let mut total = 0.0;
        for id in sample.stage_ids() {
            let budget = f64::from(sample.stages.budget(id)?);
            let mut alone = none.clone();
            alone.on.insert(id, true);
            if start.is_on(id) {
                total += budget;
            }
            cases.push(Case {
                name: format!("{}/{id}", sample.name),
                sample: i,
                state: alone,
                budget: Some(budget),
            });
        }
        // An end pass, such as the zoomed inset, has no budget: its time would land on the stages.
        let mut all = start;
        for t in &sample.toggles {
            if matches!(t.kind, Kind::End(_)) {
                all.on.insert(t.id, false);
            }
        }
        cases.push(Case {
            name: format!("{}/all", sample.name),
            sample: i,
            state: all,
            budget: Some(total),
        });
    }
    Ok((all, cases))
}

/// One sample at its key time, drawn again and again.
pub struct Bench {
    canvas: Canvas,
    drawer: Drawer,
    sample: usize,
    state: Option<State>,
}

impl Bench {
    #[must_use]
    pub fn new(gpu: &Gpu) -> Self {
        Self {
            canvas: Canvas::new(gpu, SIZE),
            drawer: Drawer::new(gpu, Canvas::FORMAT),
            sample: 0,
            state: None,
        }
    }

    /// # Errors
    /// If the passes of the case are wrong.
    pub fn set(&mut self, gpu: &Gpu, samples: &[Sample], case: &Case) -> crate::Result {
        if self.sample != case.sample {
            // Another sample may have another number of views.
            self.drawer = Drawer::new(gpu, Canvas::FORMAT);
        }
        self.sample = case.sample;
        self.drawer.set(gpu, &samples[case.sample], &case.state);
        if let Some(e) = self.drawer.error() {
            return Err(format!("{}: {e}", case.name).into());
        }
        self.state = Some(case.state.clone());
        Ok(())
    }

    pub fn draw(&mut self, gpu: &Gpu, samples: &[Sample]) {
        let sample = &samples[self.sample];
        let state = self.state.get_or_insert_with(|| State::new(sample));
        let frame = self.canvas.frame();
        self.drawer
            .draw(gpu, &frame, sample, state, sample.key_time, None);
    }
}

/// A table of the milliseconds of each case, and whether each fits its budget. A stage counts
/// against the scene of its own sample.
#[must_use]
pub fn verdict(cases: &[Case], times: &[f64], gpu: &str) -> (String, bool) {
    let mut fits = true;
    let mut table = format!("{gpu}, {} x {}\n", SIZE[0], SIZE[1]);
    let _ = writeln!(
        table,
        "{:<24} {:>8} {:>8} {:>8}",
        "", "frame", "post", "budget"
    );
    let mut scene = 0.0;
    for (case, &time) in cases.iter().zip(times) {
        let (post, budget, over) = match case.budget {
            Some(budget) => {
                let post = time - scene;
                (format!("{post:.2}"), format!("{budget:.2}"), post > budget)
            }
            None => {
                scene = time;
                (String::new(), String::new(), false)
            }
        };
        let over = over || time > FRAME_BUDGET;
        fits &= !over;
        let note = if over { "  over budget" } else { "" };
        let _ = writeln!(
            table,
            "{:<24} {time:>8.2} {post:>8} {budget:>8}{note}",
            case.name
        );
    }
    let _ = writeln!(
        table,
        "A frame may take {FRAME_BUDGET:.1} ms. Milliseconds on the graphics card."
    );
    (table, fits)
}

/// Measures every case natively and gives the table and whether all fit.
///
/// # Errors
/// If there is no graphics card, or a case doesn't draw.
#[cfg(not(target_arch = "wasm32"))]
pub fn measure(only: Option<&str>) -> crate::Result<(String, bool)> {
    use web_time::Instant;
    let gpu = pollster::block_on(Gpu::new())?;
    let (samples, cases) = cases(only)?;
    let mut bench = Bench::new(&gpu);
    let mut times = vec![f64::MAX; cases.len()];
    let warm = Instant::now();
    while warm.elapsed().as_secs_f64() < WARM_UP {
        bench.draw(&gpu, &samples);
        gpu.wait()?;
    }
    for _ in 0..TRIES {
        for (case, best) in cases.iter().zip(&mut times) {
            bench.set(&gpu, &samples, case)?;
            for _ in 0..3 {
                bench.draw(&gpu, &samples);
            }
            gpu.wait()?;
            let start = Instant::now();
            for _ in 0..FRAMES {
                bench.draw(&gpu, &samples);
            }
            gpu.wait()?;
            let each = start.elapsed().as_secs_f64() * 1000.0 / f64::from(FRAMES);
            *best = best.min(each);
        }
    }
    Ok(verdict(&cases, &times, &gpu.name()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_sample_has_its_scene_each_stage_and_all() {
        let (samples, all) = cases(None).unwrap();
        for (i, sample) in samples.iter().enumerate() {
            let names: Vec<&str> = all
                .iter()
                .filter(|c| c.sample == i)
                .map(|c| c.name.as_str())
                .collect();
            assert_eq!(names[0], format!("{}/scene", sample.name));
            assert_eq!(*names.last().unwrap(), format!("{}/all", sample.name));
            assert_eq!(names.len(), sample.stage_ids().count() + 2);
        }
        let (_, one) = cases(Some("materials")).unwrap();
        assert!(one.iter().all(|c| c.name.starts_with("materials/")));
        assert!(cases(Some("nothing")).is_err());
    }

    #[test]
    fn a_stage_alone_has_only_that_stage_on() {
        let (samples, all) = cases(Some("materials")).unwrap();
        let fxaa = all.iter().find(|c| c.name == "materials/fxaa").unwrap();
        let on: Vec<&str> = samples[0]
            .toggles
            .iter()
            .filter(|t| fxaa.state.is_on(t.id))
            .map(|t| t.id)
            .collect();
        // The scene keeps its own switches: the probe is measured, the split is not.
        assert_eq!(
            on,
            ["pictures", "normals", "sun", "lamps", "probes", "fxaa"]
        );
    }

    #[test]
    fn all_has_no_end_pass_on_since_it_has_no_budget() {
        let (samples, all) = cases(None).unwrap();
        let mut checked = 0;
        for case in all.iter().filter(|c| c.name.ends_with("/all")) {
            for t in &samples[case.sample].toggles {
                if matches!(t.kind, Kind::End(_)) {
                    assert!(!case.state.is_on(t.id), "{}: {}", case.name, t.id);
                    checked += 1;
                }
            }
        }
        // The inset of anti-aliasing starts on.
        assert!(checked > 0);
    }

    #[test]
    fn a_stage_or_a_frame_over_its_budget_fails() {
        let (_, cases) = cases(None).unwrap();
        let fine: Vec<f64> = cases
            .iter()
            .map(|c| 2.0 + c.budget.unwrap_or(0.0) * 0.5)
            .collect();
        assert!(verdict(&cases, &fine, "test").1);
        let mut slow_stage = fine.clone();
        let i = cases.iter().position(|c| c.budget.is_some()).unwrap();
        slow_stage[i] = 2.0 + cases[i].budget.unwrap() * 1.5;
        let (table, fits) = verdict(&cases, &slow_stage, "test");
        assert!(!fits && table.contains("over budget"), "{table}");
        let mut slow_frame = fine;
        slow_frame[0] = FRAME_BUDGET + 0.1;
        assert!(!verdict(&cases, &slow_frame, "test").1);
    }

    /// Draws each case once, on a device that draws nothing. wgpu still checks each call, and the
    /// chain checks each shader.
    #[test]
    fn every_case_draws() {
        let gpu = Gpu::noop();
        let (samples, cases) = cases(None).unwrap();
        let mut bench = Bench::new(&gpu);
        for case in &cases {
            bench.set(&gpu, &samples, case).unwrap();
            bench.draw(&gpu, &samples);
        }
    }
}
