use crate::compose::Compose;
use crate::panel::{self, Panel};
use crate::readout::Readout;
use crate::{Play, Sample, Scene, State, look, samples};
use kepler_math::Vec3;
use kepler_render::post::Passes;
use kepler_render::{Canvas, Frame, Gpu, Renderer, Stats, View};
use kepler_vfx::Particles;
use std::collections::BTreeMap;
use wgpu::TextureFormat;

/// Draws frames of a sample: its scene through its post passes, one renderer for each view, and
/// the panel over it. To compare probes, two renderers draw the same view, one without them.
pub struct Drawer {
    format: TextureFormat,
    renderers: Vec<Renderer>,
    /// That of the renderers: the frame's for one, a canvas's for several.
    renderer_format: TextureFormat,
    /// One for each view when there are several.
    canvases: Vec<Canvas>,
    compose: Option<Compose>,
    panel: Panel,
    passes: Option<Passes>,
    error: Option<String>,
    /// While the stats are shown.
    readout: Option<Readout>,
    /// The renderers of the last frame.
    used: usize,
    /// The scene of the last frame. A frame with the same switches, dials and time draws it again
    /// instead of making it: a scene of many figures costs the processor more than the card. With
    /// whether it compares probes.
    scene: Option<(Key, Scene, bool)>,
    /// One for each effect of the scene, for frames of this format.
    particles: Vec<(TextureFormat, Particles)>,
}

impl Drawer {
    /// `format` is that of the frames.
    #[must_use]
    pub fn new(gpu: &Gpu, format: TextureFormat) -> Self {
        Self {
            format,
            renderers: vec![],
            renderer_format: format,
            canvases: vec![],
            compose: None,
            panel: Panel::new(gpu, format),
            passes: None,
            error: None,
            readout: None,
            used: 0,
            scene: None,
            particles: vec![],
        }
    }

    /// Whether the renderers measure each frame, for the stats.
    pub fn set_measured(&mut self, gpu: &Gpu, on: bool) {
        self.readout = on.then(|| Readout::new(gpu, self.format));
        for renderer in &mut self.renderers {
            renderer.set_measured(gpu, on);
        }
    }

    /// Whether the renderers measure each frame.
    #[must_use]
    pub fn is_measured(&self) -> bool {
        self.readout.is_some()
    }

    /// A frame at `at` seconds, `interval` milliseconds after the one before, after one that
    /// took `cpu` milliseconds to draw. Only while measured.
    pub fn tick(&mut self, at: f64, interval: f64, cpu: f64) {
        if let Some(readout) = &mut self.readout {
            readout.history.push(at, interval, cpu);
        }
    }

    /// What the last frame cost, with all its views.
    #[must_use]
    pub fn stats(&self) -> Stats {
        let mut stats = Stats::default();
        for renderer in &self.renderers[..self.used.min(self.renderers.len())] {
            stats.add(renderer.stats());
        }
        stats
    }

    /// The stats at the top right, while measured. `scale` is pixels per point.
    pub fn draw_stats(&mut self, gpu: &Gpu, frame: &Frame, scale: f32) {
        let stats = self.stats();
        if let Some(readout) = &mut self.readout {
            readout.draw(gpu, frame, &stats, scale);
        }
    }

    /// Makes the post passes for `state`. Call it when a switch, a dial or the split changed. If
    /// they are wrong, it draws without post effects and [`Drawer::error`] says why.
    pub fn set(&mut self, gpu: &Gpu, sample: &Sample, state: &State) {
        self.error = None;
        self.passes = match look::passes(sample, state) {
            Ok(passes) => passes,
            Err(e) => {
                self.error = Some(e.to_string());
                None
            }
        };
        self.renew(gpu);
    }

    /// As [`Drawer::set`], but with no stage on the scene still draws into the layers that post
    /// effects read, and goes from them to the frame as it is. Those layers cost the scene more
    /// than the frame alone, and any stage brings them: the bench counts a stage from here.
    pub fn set_layered(&mut self, gpu: &Gpu, sample: &Sample, state: &State) {
        self.set(gpu, sample, state);
        if self.passes.is_none() && self.error.is_none() {
            self.passes = Some(Passes::default());
            self.renew(gpu);
        }
    }

    /// Gives each renderer the passes again.
    fn renew(&mut self, gpu: &Gpu) {
        let renderers = std::mem::take(&mut self.renderers);
        for renderer in renderers {
            self.add(gpu, renderer);
        }
    }

    fn add(&mut self, gpu: &Gpu, mut renderer: Renderer) {
        if self.readout.is_some() {
            renderer.set_measured(gpu, true);
        }
        if let Err(e) = renderer.set_post(gpu, self.passes.as_ref()) {
            self.error = Some(e.to_string());
            self.passes = None;
            // Without post effects it can't be wrong.
            let _ = renderer.set_post(gpu, None);
        }
        self.renderers.push(renderer);
    }

    /// Why the post effects are off, if they had to be.
    #[must_use]
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Whether each renderer draws with post effects.
    #[must_use]
    pub fn has_post(&self) -> bool {
        self.renderers.iter().all(Renderer::has_post) && self.passes.is_some()
    }

    /// The scene at `time` seconds, then the panel unless `panel` is `None`. It is the scale
    /// factor of the screen.
    pub fn draw(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        sample: &Sample,
        state: &State,
        time: f32,
        panel: Option<f32>,
    ) {
        let key = Key {
            sample: sample.name,
            on: state.on.clone(),
            dials: state.dials.clone(),
            time: time.to_bits(),
        };
        let (scene, compare) = match self.scene.take() {
            Some((last, scene, compare)) if last == key => (scene, compare),
            _ => {
                let mut scene = (sample.scene)(state, time);
                if scene.views.is_empty() {
                    scene.views.push(default_view());
                }
                let compare = scene.compare_probes && scene.views.len() == 1;
                if compare {
                    scene.views.push(scene.views[0]);
                }
                (scene, compare)
            }
        };
        let count = scene.views.len();
        self.used = count;
        let format = if count == 1 {
            self.format
        } else {
            Canvas::FORMAT
        };
        if format != self.renderer_format {
            self.renderers.clear();
            self.renderer_format = format;
        }
        while self.renderers.len() < count {
            let renderer = Renderer::new(gpu, format);
            self.add(gpu, renderer);
        }
        for (i, renderer) in self.renderers[..count].iter_mut().enumerate() {
            renderer.set_lights(&scene.lights);
            renderer.set_cookies(gpu, &scene.cookies);
            let bare = compare && i == 0;
            renderer.set_probes(if bare { &[] } else { &scene.probes });
            renderer.set_culling(state.culling(sample));
        }
        self.play(gpu, &scene.effects, format);
        if count == 1 {
            let view = state.turned(scene.views[0]);
            self.renderers[0].draw_with_figures(
                gpu,
                frame,
                &view,
                &scene.things,
                &[],
                &scene.figures,
            );
            self.draw_effects(gpu, frame, &view);
        } else {
            let [width, height] = frame.size();
            let columns = if compare { 1 } else { count as u32 };
            let size = [(width / columns).max(1), height.max(1)];
            if self.canvases.len() != count || self.canvases[0].frame().size() != size {
                self.canvases = (0..count).map(|_| Canvas::new(gpu, size)).collect();
            }
            for ((view, renderer), canvas) in scene
                .views
                .iter()
                .zip(&mut self.renderers)
                .zip(&self.canvases)
            {
                let view = state.turned(*view);
                renderer.draw_with_figures(
                    gpu,
                    &canvas.frame(),
                    &view,
                    &scene.things,
                    &[],
                    &scene.figures,
                );
                for (_, particles) in &self.particles {
                    particles.draw(gpu, &canvas.frame(), &view);
                }
            }
            let compose = self
                .compose
                .get_or_insert_with(|| Compose::new(gpu, self.format));
            if compare {
                let [left, right] = [&self.canvases[0], &self.canvases[1]];
                compose.split(gpu, frame, left, right, state.split_at);
            } else {
                compose.draw(gpu, frame, &self.canvases);
            }
        }
        if let Some(scale) = panel {
            let lines = panel::lines(sample, state, self.error.as_deref());
            self.panel.draw(gpu, frame, &lines, scale);
        }
        self.scene = Some((key, scene, compare));
    }
}

/// What a scene is made from, besides the function of its sample: the camera turns afterwards.
#[derive(PartialEq)]
struct Key {
    sample: &'static str,
    on: BTreeMap<&'static str, bool>,
    dials: BTreeMap<(&'static str, &'static str), f32>,
    time: u32,
}

impl Drawer {
    /// Brings each effect to its time, with particles made for frames of `format`.
    fn play(&mut self, gpu: &Gpu, plays: &[Play], format: TextureFormat) {
        self.particles.truncate(plays.len());
        for (i, play) in plays.iter().enumerate() {
            let fits = self
                .particles
                .get(i)
                .is_some_and(|(f, p)| *f == format && p.effect() == &*play.effect);
            if !fits {
                let made = (format, Particles::new(gpu, &play.effect, format));
                if i < self.particles.len() {
                    self.particles[i] = made;
                } else {
                    self.particles.push(made);
                }
            }
            self.particles[i].1.run_to(gpu, play.time);
        }
    }

    fn draw_effects(&self, gpu: &Gpu, frame: &Frame, view: &View) {
        for (_, particles) in &self.particles {
            particles.draw(gpu, frame, view);
        }
    }
}

/// For a scene without a camera: from above and in front of the middle.
fn default_view() -> View {
    samples::view(
        Vec3::new(0.0, 3.0, 8.0),
        Vec3::new(0.0, 0.5, 0.0),
        Vec3::new(0.3, 1.0, 0.5),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples::materials;
    use crate::{Scene, Toggle};

    /// Materials, seen from two places.
    fn two_views(state: &State, time: f32) -> Scene {
        let mut scene = (materials::sample().scene)(state, time);
        let mut other = scene.views[0];
        other.eye.x += 2.0;
        scene.views.push(other);
        scene
    }

    #[test]
    fn several_views_each_get_a_renderer_and_a_column() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [320, 180]);
        let mut sample = materials::sample();
        sample.scene = two_views;
        let state = State::new(&sample);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        for _ in 0..2 {
            drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, Some(1.0));
        }
        assert_eq!((drawer.renderers.len(), drawer.canvases.len()), (2, 2));
        assert_eq!(drawer.canvases[0].frame().size(), [160, 180]);
        assert!(drawer.has_post() && drawer.error().is_none());
        // A new size makes new columns.
        let wide = Canvas::new(&gpu, [400, 100]);
        drawer.draw(&gpu, &wide.frame(), &sample, &state, 0.0, None);
        assert_eq!(drawer.canvases[1].frame().size(), [200, 100]);
    }

    #[test]
    fn measured_frames_give_the_stats_of_every_view() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [320, 180]);
        let mut sample = materials::sample();
        sample.scene = two_views;
        let state = State::new(&sample);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        drawer.tick(0.0, 16.0, 2.0);
        assert!(!drawer.is_measured(), "only while measured");
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, None);
        let one = drawer.renderers[0].stats().clone();
        assert!(one.draw_calls > 0 && one.times == kepler_render::Times::Off);
        // The views stand apart, so their shadows may draw different casters.
        let other = drawer.renderers[1].stats();
        let both = drawer.stats();
        assert_eq!(
            (both.draw_calls, both.triangles),
            (
                one.draw_calls + other.draw_calls,
                one.triangles + other.triangles
            )
        );
        drawer.set_measured(&gpu, true);
        assert!(drawer.is_measured());
        for i in 0..3 {
            drawer.tick(f64::from(i) * 0.016, 16.0, 2.0);
            drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, Some(1.0));
            drawer.draw_stats(&gpu, &canvas.frame(), 1.0);
            gpu.wait().unwrap();
        }
        let stats = drawer.stats();
        assert!(matches!(stats.times, kepler_render::Times::Measured { .. }));
        assert_eq!(stats.fullest_cluster, Some(0));
        // A renderer made later measures too.
        drawer.set(&gpu, &sample, &state);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, None);
        assert_ne!(drawer.stats().times, kepler_render::Times::Off);
        drawer.set_measured(&gpu, false);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, None);
        assert_eq!(drawer.stats().times, kepler_render::Times::Off);
        drawer.draw_stats(&gpu, &canvas.frame(), 1.0);
    }

    /// The split of probes draws the view twice, each as large as the frame.
    #[test]
    fn comparing_probes_draws_the_view_twice_and_one_without_them() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [96, 64]);
        let sample = materials::sample();
        let mut state = State::new(&sample);
        state.on.insert("compare_probes", true);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, Some(1.0));
        assert_eq!((drawer.renderers.len(), drawer.canvases.len()), (2, 2));
        assert_eq!(drawer.canvases[1].frame().size(), [96, 64]);
        assert!(drawer.has_post());
        state.on.insert("compare_probes", false);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, None);
        assert_eq!(drawer.renderers.len(), 2, "kept, as they draw canvases too");
    }

    /// The bench draws the same frame again and again: the scene is made once. A switch or
    /// another time makes it again.
    #[test]
    fn the_same_switches_and_time_draw_the_last_scene_again() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static MADE: AtomicUsize = AtomicUsize::new(0);
        fn counted(state: &State, time: f32) -> Scene {
            MADE.fetch_add(1, Ordering::Relaxed);
            (materials::sample().scene)(state, time)
        }
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [64, 64]);
        let mut sample = materials::sample();
        sample.scene = counted;
        let mut state = State::new(&sample);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        let mut draw = |state: &State, time| {
            drawer.draw(&gpu, &canvas.frame(), &sample, state, time, None);
            MADE.load(Ordering::Relaxed)
        };
        assert_eq!([draw(&state, 0.0), draw(&state, 0.0)], [1, 1]);
        // The camera turns after the scene is made.
        state.yaw = 1.0;
        assert_eq!(draw(&state, 0.0), 1);
        assert_eq!(draw(&state, 0.5), 2);
        state.on.insert("lamps", false);
        assert_eq!(draw(&state, 0.5), 3);
        state.dials.insert(("tone_map", "exposure"), 2.0);
        assert_eq!(draw(&state, 0.5), 4);
    }

    #[test]
    fn a_scene_without_a_camera_gets_one() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [64, 64]);
        let mut sample = materials::sample();
        sample.scene = |_, _| Scene::default();
        let state = State::new(&sample);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, Some(1.0));
        assert_eq!((drawer.renderers.len(), drawer.canvases.len()), (1, 0));
    }

    #[test]
    fn a_wrong_stage_draws_without_post_effects_and_says_why() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, [64, 64]);
        let mut sample = materials::sample();
        sample
            .toggles
            .push(Toggle::stage("sharpen", "Sharpen", true));
        let state = State::new(&sample);
        let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
        drawer.set(&gpu, &sample, &state);
        drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, Some(1.0));
        assert!(drawer.error().unwrap().contains("sharpen"));
        assert!(!drawer.has_post());
        // Without it again, the error goes.
        let mut fixed = state.clone();
        fixed.on.insert("sharpen", false);
        drawer.set(&gpu, &sample, &fixed);
        assert!(drawer.error().is_none() && drawer.has_post());
    }
}
