//! How long a frame of each sample takes on the graphics card: the scene alone, the scene in the
//! layers that post effects read, each of its stages alone, and all its stages that are on at the
//! start, against the budget of each stage and of a frame. A stage counts from the scene in layers. A sample with a switch for culling is measured once more with it off, to compare.
//! `kepler-render-samples --bench` measures natively, `node samples/render/web/run.mjs bench` in a
//! browser. With `--raw` it prints only the times, which `cargo xtask frames` compares with `main`'s
//! on a software rasterizer: see docs/decisions/0008-frame-budgets.md. With `--trace` it also says,
//! for each frame, what culling chose and what the card said of it, and the time of each pass.

use crate::{Drawer, Kind, Sample, State, samples};
use kepler_render::{Canvas, Gpu, Stats, Times};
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

/// How a measurement runs. The default is what the budgets hold for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub size: [u32; 2],
    pub frames: u32,
    pub tries: u32,
    /// Counts the processor time of all the program's threads instead of the time that passes.
    pub cpu: bool,
    /// Measures each frame on the card too, and says what it cost, with [`trace`]. Reading the
    /// timestamps back costs a little time.
    pub trace: bool,
}

impl Default for Plan {
    fn default() -> Self {
        Self {
            size: SIZE,
            frames: FRAMES,
            tries: TRIES,
            cpu: false,
            trace: false,
        }
    }
}

/// Milliseconds that the threads of this program ran, on Linux. A software rasterizer draws on the
/// processor, so this measures its work, and other programs on a busy machine change it much less
/// than the time that passes: they take turns on the cores, not work from us. The clock of the
/// process keeps the time of a thread that has ended, so it never goes back.
///
/// # Errors
/// Elsewhere.
#[cfg(not(target_arch = "wasm32"))]
pub fn cpu_ms() -> crate::Result<f64> {
    #[cfg(target_os = "linux")]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        #[expect(clippy::cast_precision_loss, reason = "milliseconds, not exact")]
        Ok(t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6)
    }
    #[cfg(not(target_os = "linux"))]
    Err("the processor time needs Linux".into())
}

/// What a frame draws in one measurement.
pub struct Case {
    /// The sample, then what is on, such as `bloom/bloom`.
    pub name: String,
    pub sample: usize,
    pub state: State,
    /// Milliseconds over the scene in layers, from the `stage.toml` of each stage that is on.
    pub budget: Option<f64>,
    /// Whether the scene draws into the layers that post effects read, also with no stage on.
    pub layered: bool,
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
        // The scene's own switches, and culling, stay as they start.
        for t in &sample.toggles {
            if t.is_scene() {
                none.on.insert(t.id, t.on);
            }
        }
        cases.push(Case {
            name: format!("{}/scene", sample.name),
            sample: i,
            state: none.clone(),
            budget: None,
            layered: false,
        });
        // Any stage makes the scene draw into layers, which costs it more than the frame alone,
        // and most with a heavy shader, such as that of area lights (#661). The stages count from
        // the scene in layers, so that cost lands on none of them.
        if sample.stage_ids().next().is_some() {
            cases.push(Case {
                name: format!("{}/layers", sample.name),
                sample: i,
                state: none.clone(),
                budget: None,
                layered: true,
            });
        }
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
                layered: true,
            });
        }
        // An end pass, such as the zoomed inset, has no budget: its time would land on the stages.
        let mut all = start;
        for t in &sample.toggles {
            if matches!(t.kind, Kind::End(_)) {
                all.on.insert(t.id, false);
            }
        }
        // The same frame with culling on, to compare: it has no budget of its own.
        let culled = sample
            .toggles
            .iter()
            .find(|t| matches!(t.kind, Kind::Culling) && !t.on)
            .map(|t| {
                let mut on = all.clone();
                on.on.insert(t.id, true);
                on
            });
        cases.push(Case {
            name: format!("{}/all", sample.name),
            sample: i,
            state: all,
            budget: Some(total),
            layered: true,
        });
        if let Some(state) = culled {
            cases.push(Case {
                name: format!("{}/all, culling on", sample.name),
                sample: i,
                state,
                budget: None,
                layered: true,
            });
        }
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
    pub fn new(gpu: &Gpu, size: [u32; 2]) -> Self {
        Self {
            canvas: Canvas::new(gpu, size),
            drawer: Drawer::new(gpu, Canvas::FORMAT),
            sample: 0,
            state: None,
        }
    }

    /// Whether the card measures each frame, for [`Bench::stats`].
    pub fn set_measured(&mut self, gpu: &Gpu, on: bool) {
        self.drawer.set_measured(gpu, on);
    }

    /// What the last frame cost. The card's times and answers are those of a few frames back.
    #[must_use]
    pub fn stats(&self) -> Stats {
        self.drawer.stats()
    }

    /// # Errors
    /// If the passes of the case are wrong.
    pub fn set(&mut self, gpu: &Gpu, samples: &[Sample], case: &Case) -> crate::Result {
        if self.sample != case.sample {
            // Another sample may have another number of views.
            let measured = self.drawer.is_measured();
            self.drawer = Drawer::new(gpu, Canvas::FORMAT);
            self.drawer.set_measured(gpu, measured);
        }
        self.sample = case.sample;
        let (sample, state) = (&samples[case.sample], &case.state);
        if case.layered {
            self.drawer.set_layered(gpu, sample, state);
        } else {
            self.drawer.set(gpu, sample, state);
        }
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

/// Only the milliseconds of each case, for a program: a first line from `#` that names the graphics
/// card and the size, then a line per case with its name, a tab and its time. No budget counts,
/// since a software rasterizer or another size has its own times.
#[must_use]
pub fn raw(cases: &[Case], times: &[f64], gpu: &str, size: [u32; 2]) -> String {
    let mut text = format!("# {gpu}, {} x {}\n", size[0], size[1]);
    for (case, time) in cases.iter().zip(times) {
        let _ = writeln!(text, "{}\t{time:.4}", case.name);
    }
    text
}

/// One line of `--trace`: frame `frame` of `case`, whose call to draw took `elapsed` milliseconds
/// on the clock, waits for the card included, and what the renderers said of it. Culling's counts are of the whole frame, the
/// card's answer and times of a frame a few back.
#[must_use]
pub fn trace(case: &str, frame: u32, elapsed: f64, stats: &Stats) -> String {
    let c = &stats.culling;
    let mut line = format!(
        "{case} #{frame}: draw took {elapsed:.2} ms, {} draws, {} triangles; culling {}",
        stats.draw_calls,
        stats.triangles,
        if c.on { "on" } else { "off" },
    );
    if c.resting > 0 {
        let _ = write!(line, ", rests {} frames", c.resting);
    }
    let _ = write!(
        line,
        ", may hide {} triangles, costs {:.1} MB",
        c.hideable,
        mb(c.cost)
    );
    match c.heard {
        Some(h) => {
            let _ = write!(
                line,
                "; heard: {} of {} instances early, {} late, {} triangles hidden, {}",
                h.early,
                h.instances,
                h.late,
                h.hidden,
                if h.paid { "paid" } else { "didn't pay" }
            );
        }
        None => line.push_str("; heard nothing yet"),
    }
    match &stats.times {
        Times::Measured { parts, frame } => {
            let _ = write!(line, "; gpu {frame:.2} ms:");
            for (name, ms) in parts {
                let _ = write!(line, " {name} {ms:.2},");
            }
            line.pop();
        }
        Times::Missing => line.push_str("; no timestamps on this card"),
        Times::Waiting | Times::Off => line.push_str("; gpu -"),
    }
    line
}

#[allow(clippy::cast_precision_loss)] // Megabytes, not exact.
fn mb(bytes: u64) -> f64 {
    bytes as f64 / 1e6
}

/// What [`measure`] found.
pub struct Measured {
    pub cases: Vec<Case>,
    /// Milliseconds of each case, the fastest try.
    pub times: Vec<f64>,
    pub gpu: String,
    /// With [`Plan::trace`], a line for each frame measured, from [`trace`].
    pub trace: Vec<String>,
}

/// Measures every case natively.
///
/// # Errors
/// If there is no graphics card, or a case doesn't draw.
#[cfg(not(target_arch = "wasm32"))]
pub fn measure(only: Option<&str>, plan: Plan) -> crate::Result<Measured> {
    let gpu = pollster::block_on(Gpu::new())?;
    measure_on(&gpu, only, plan)
}

/// A clock in milliseconds that never goes back. The processor time of the process can, by a
/// little, as the kernel sums its threads, and on a busy machine a frame that draws nothing then
/// took less than nothing. A reading that goes back counts as the last one, so a measurement is
/// never negative.
#[cfg(not(target_arch = "wasm32"))]
struct Forward<F> {
    read: F,
    last: f64,
}

#[cfg(not(target_arch = "wasm32"))]
impl<F: FnMut() -> crate::Result<f64>> Forward<F> {
    fn new(read: F) -> Self {
        Self {
            read,
            last: f64::NEG_INFINITY,
        }
    }

    /// # Errors
    /// If the clock can't be read, or gives no number.
    fn now(&mut self) -> crate::Result<f64> {
        let t = (self.read)()?;
        if !t.is_finite() {
            return Err(format!("the clock gave {t} ms").into());
        }
        self.last = self.last.max(t);
        Ok(self.last)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn measure_on(gpu: &Gpu, only: Option<&str>, plan: Plan) -> crate::Result<Measured> {
    let start = web_time::Instant::now();
    measure_with(gpu, only, plan, || {
        if plan.cpu {
            cpu_ms()
        } else {
            Ok(start.elapsed().as_secs_f64() * 1000.0)
        }
    })
}

/// [`measure_on`] with the clock `read`, in milliseconds.
#[cfg(not(target_arch = "wasm32"))]
fn measure_with(
    gpu: &Gpu,
    only: Option<&str>,
    plan: Plan,
    read: impl FnMut() -> crate::Result<f64>,
) -> crate::Result<Measured> {
    use web_time::Instant;
    let start = Instant::now();
    let mut clock = Forward::new(read);
    let (samples, cases) = cases(only)?;
    let mut bench = Bench::new(gpu, plan.size);
    bench.set_measured(gpu, plan.trace);
    let mut lines = vec![];
    let mut times = vec![f64::MAX; cases.len()];
    while start.elapsed().as_secs_f64() < WARM_UP {
        bench.draw(gpu, &samples);
        gpu.wait()?;
    }
    for _ in 0..plan.tries {
        for (case, best) in cases.iter().zip(&mut times) {
            bench.set(gpu, &samples, case)?;
            for _ in 0..3 {
                bench.draw(gpu, &samples);
            }
            gpu.wait()?;
            let before = clock.now()?;
            for frame in 0..plan.frames {
                let start = Instant::now();
                bench.draw(gpu, &samples);
                if plan.trace {
                    // The clock, also with `--cpu`: the processor time of the whole process
                    // counts other threads, so it can't be laid on one call.
                    let elapsed = start.elapsed().as_secs_f64() * 1000.0;
                    lines.push(trace(&case.name, frame, elapsed, &bench.stats()));
                }
            }
            gpu.wait()?;
            let each = (clock.now()? - before) / f64::from(plan.frames);
            *best = best.min(each);
        }
    }
    Ok(Measured {
        cases,
        times,
        gpu: gpu.name(),
        trace: lines,
    })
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
            let stages = sample.stage_ids().count();
            if stages > 0 {
                assert_eq!(names[1], format!("{}/layers", sample.name));
            }
            let culls = sample
                .toggles
                .iter()
                .any(|t| matches!(t.kind, Kind::Culling));
            let all = format!("{}/all", sample.name);
            if culls {
                assert_eq!(names[names.len() - 2], all);
                assert_eq!(*names.last().unwrap(), format!("{all}, culling on"));
            } else {
                assert_eq!(*names.last().unwrap(), all);
            }
            assert_eq!(
                names.len(),
                stages + 2 + usize::from(stages > 0) + usize::from(culls)
            );
        }
        let (_, one) = cases(Some("materials")).unwrap();
        assert!(one.iter().all(|c| c.name.starts_with("materials/")));
        assert!(cases(Some("nothing")).is_err());
    }

    /// Any stage makes the scene draw into layers, which costs it more than the frame alone: on an
    /// M1 Max 0.9 ms more with the area lights of `lighting` (#661). A stage counts from the scene
    /// in layers, so that cost lands on none of them.
    #[test]
    fn a_stage_counts_from_the_scene_in_layers() {
        let (_, cases) = cases(Some("lighting")).unwrap();
        let names: Vec<&str> = cases.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "lighting/scene",
                "lighting/layers",
                "lighting/exposure",
                "lighting/tone_map",
                "lighting/all"
            ]
        );
        assert!(!cases[0].layered && cases[1..].iter().all(|c| c.layered));
        assert_eq!(cases[1].state, cases[0].state, "only the layers differ");
        assert_eq!(cases[1].budget, None);
        // The numbers of #661: the stages take 0.16 ms over the scene in layers, which takes 0.93
        // ms more than the frame alone.
        let all = cases[4].budget.unwrap();
        let times = [5.0, 5.93, 6.0, 6.0, 5.93 + all - 0.01];
        let (table, fits) = verdict(&cases, &times, "test");
        assert!(fits, "{table}");
        let slow = [5.0, 5.0, 5.1, 5.1, 5.0 + all + 0.01];
        assert!(!verdict(&cases, &slow, "test").1);
    }

    /// The scene in layers draws with post effects though no stage is on, the scene alone without.
    #[test]
    fn the_scene_in_layers_draws_with_post_effects() {
        let gpu = Gpu::noop();
        let (samples, cases) = cases(Some("lighting")).unwrap();
        let mut bench = Bench::new(&gpu, [64, 36]);
        for (case, post) in cases.iter().zip([false, true, true, true, true]) {
            bench.set(&gpu, &samples, case).unwrap();
            bench.draw(&gpu, &samples);
            assert_eq!(bench.drawer.has_post(), post, "{}", case.name);
            assert_eq!(bench.drawer.error(), None, "{}", case.name);
        }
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

    /// The street is measured without culling, as it starts, also alone, and once more with it,
    /// as its switch decides.
    #[test]
    fn a_sample_that_culls_is_measured_with_and_without_culling() {
        let (samples, all) = cases(Some("street")).unwrap();
        let culling = |name: &str| {
            let case = all.iter().find(|c| c.name == name).unwrap();
            case.state.culling(&samples[0])
        };
        for name in ["street/scene", "street/fxaa", "street/all"] {
            assert_eq!(culling(name), kepler_render::Culling::Off, "{name}");
        }
        assert_eq!(
            culling("street/all, culling on"),
            kepler_render::Culling::Auto
        );
        let on = all.iter().find(|c| c.name.ends_with("culling on")).unwrap();
        let off = all.iter().find(|c| c.name == "street/all").unwrap();
        let mut same = on.state.clone();
        same.on.insert("culling", false);
        assert_eq!(same, off.state, "only culling differs");
        assert_eq!(on.budget, None);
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

    #[test]
    fn raw_has_the_card_then_a_line_per_case() {
        let (_, cases) = cases(Some("occlusion")).unwrap();
        let times: Vec<f64> = (0..cases.len()).map(|i| i as f64 + 0.5).collect();
        let text = raw(&cases, &times, "llvmpipe", [640, 360]);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("# llvmpipe, 640 x 360"));
        assert_eq!(lines.next(), Some("occlusion/scene\t0.5000"));
        assert_eq!(lines.count(), cases.len() - 1);
    }

    /// Measures on a device that draws nothing: one time per case, as many tries as the plan says.
    #[test]
    fn measure_gives_a_time_per_case() {
        let gpu = Gpu::noop();
        for cpu in [false, true] {
            let plan = Plan {
                size: [64, 36],
                frames: 1,
                tries: 1,
                cpu,
                trace: false,
            };
            let m = measure_on(&gpu, Some("bloom"), plan).unwrap();
            assert_eq!(m.times.len(), m.cases.len());
            assert!(m.trace.is_empty());
            assert!(m.times.iter().all(|t| t.is_finite() && *t >= 0.0));
            assert!(measure_on(&gpu, Some("nothing"), plan).is_err());
        }
    }

    /// The processor time of the process can go back a little on a busy machine. A clock that
    /// only goes back still gives times of zero, not below.
    #[test]
    fn a_clock_that_goes_back_gives_no_negative_time() {
        let gpu = Gpu::noop();
        let plan = Plan {
            size: [64, 36],
            frames: 1,
            tries: 2,
            cpu: true,
            trace: false,
        };
        let mut t = 1000.0;
        let back = || {
            t -= 0.01;
            Ok(t)
        };
        let m = measure_with(&gpu, Some("bloom"), plan, back).unwrap();
        assert!(!m.times.is_empty());
        assert!(m.times.iter().all(|&t| t == 0.0), "{:?}", m.times);
    }

    #[test]
    fn the_clock_keeps_its_highest_reading_and_refuses_no_number() {
        let mut clock = Forward::new(|| Ok(f64::NAN));
        assert!(clock.now().is_err());
        let mut clock = Forward::new(|| Err("no clock".into()));
        assert!(clock.now().is_err());
        let mut readings = [3.0, 5.0, 4.0, 6.0].into_iter();
        let mut clock = Forward::new(|| Ok(readings.next().unwrap()));
        let seen: Vec<f64> = (0..4).map(|_| clock.now().unwrap()).collect();
        assert_eq!(seen, [3.0, 5.0, 5.0, 6.0]);
    }

    /// With `--trace`, a line for each frame of each case and try, that says what culling chose
    /// and heard, on a device that draws nothing.
    #[test]
    fn the_trace_says_what_culling_did_in_each_frame() {
        let gpu = Gpu::noop();
        let plan = Plan {
            size: [1920, 1080],
            frames: 6,
            tries: 1,
            cpu: false,
            trace: true,
        };
        let m = measure_on(&gpu, Some("street"), plan).unwrap();
        assert_eq!(m.trace.len(), m.cases.len() * 6);
        let last = |name: &str| {
            m.trace
                .iter()
                .rfind(|l| l.starts_with(&format!("{name} #")))
                .unwrap()
                .clone()
        };
        let on = last("street/all, culling on");
        // This card draws nothing, so it says that each figure was hidden.
        assert!(on.contains("culling on, may hide 2"), "{on}");
        assert!(on.contains("0 late"), "{on}");
        assert!(on.contains(", paid; gpu "), "{on}");
        assert!(on.contains(" cull pyramid "), "{on}");
        let off = last("street/all");
        assert!(off.contains("culling off, may hide 0 triangles"), "{off}");
    }

    #[test]
    fn a_trace_line_says_what_is_missing() {
        let mut stats = Stats {
            draw_calls: 3,
            triangles: 40,
            times: Times::Missing,
            ..Stats::default()
        };
        stats.culling.resting = 5;
        stats.culling.cost = 2_500_000;
        assert_eq!(
            trace("a/all", 2, 1.5, &stats),
            "a/all #2: draw took 1.50 ms, 3 draws, 40 triangles; culling off, rests 5 frames, \
             may hide 0 triangles, costs 2.5 MB; heard nothing yet; no timestamps on this card"
        );
        stats.times = Times::Waiting;
        stats.culling.heard = Some(kepler_render::Heard {
            instances: 9,
            early: 1,
            late: 2,
            hidden: 60,
            paid: false,
        });
        let line = trace("a/all", 2, 1.5, &stats);
        assert!(
            line.ends_with(
                "; heard: 1 of 9 instances early, 2 late, 60 triangles hidden, didn't pay; gpu -"
            ),
            "{line}"
        );
    }

    /// Linux counts the time of each thread, also of one that waits for no one.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_processor_time_grows_with_work() {
        let (before, start) = (cpu_ms().unwrap(), web_time::Instant::now());
        let mut x = 0u64;
        // A busy machine gives this thread less than all the time that passes, but not nothing.
        while cpu_ms().unwrap() - before < 5.0 && start.elapsed().as_secs() < 30 {
            x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
        }
        assert!(cpu_ms().unwrap() - before >= 5.0);
    }

    /// A thread that ends between two readings still counts: the renderer's threads come and go.
    #[cfg(target_os = "linux")]
    #[test]
    fn the_processor_time_keeps_a_thread_that_ended() {
        use rustix::time::{ClockId, clock_gettime};
        let before = cpu_ms().unwrap();
        std::thread::spawn(|| {
            let ms = || {
                let t = clock_gettime(ClockId::ThreadCPUTime);
                t.tv_sec as f64 * 1e3 + t.tv_nsec as f64 / 1e6
            };
            let mut x = 0u64;
            while ms() < 20.0 {
                x = std::hint::black_box(x.wrapping_mul(31).wrapping_add(7));
            }
        })
        .join()
        .unwrap();
        // This thread waited, so nearly all of it is the other's.
        assert!(cpu_ms().unwrap() - before >= 20.0);
    }

    /// Draws each case once, on a device that draws nothing. wgpu still checks each call, and the
    /// chain checks each shader.
    #[test]
    fn every_case_draws() {
        let gpu = Gpu::noop();
        let (samples, cases) = cases(None).unwrap();
        let mut bench = Bench::new(&gpu, [64, 36]);
        for case in &cases {
            bench.set(&gpu, &samples, case).unwrap();
            bench.draw(&gpu, &samples);
        }
    }
}
