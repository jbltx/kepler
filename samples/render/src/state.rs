use kepler_render::post::{Pass, Stages};
use kepler_render::{Culling, Figure, Light, Probe, Texture, Thing, View};
use kepler_vfx::Effect;
use std::collections::BTreeMap;
use std::sync::Arc;

/// What a switch of the panel changes.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// The post stage of the same name, in the order of the switches.
    Stage,
    /// Something the scene reads, such as whether spheres have pictures.
    Scene,
    /// Whether the graphics card culls hidden figures. Off draws every figure, to compare: the
    /// picture is the same, only the time differs.
    Culling,
    /// A pass after all stages, such as a view of one buffer. `None` when it has nothing to show,
    /// such as the buffer of a stage that is off.
    End(fn(&State) -> Option<Pass>),
}

/// One switch of the panel. Its key is its place in the list: 1 for the first.
#[derive(Clone, Copy, Debug)]
pub struct Toggle {
    /// The name of the stage, or what the scene asks for.
    pub id: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// At the start.
    pub on: bool,
}

impl Toggle {
    #[must_use]
    pub const fn stage(id: &'static str, label: &'static str, on: bool) -> Self {
        Self {
            id,
            label,
            kind: Kind::Stage,
            on,
        }
    }

    #[must_use]
    pub const fn scene(id: &'static str, label: &'static str, on: bool) -> Self {
        Self {
            id,
            label,
            kind: Kind::Scene,
            on,
        }
    }

    /// The switch of [`Kind::Culling`].
    #[must_use]
    pub const fn culling(on: bool) -> Self {
        Self {
            id: "culling",
            label: "Culling of hidden figures on the graphics card",
            kind: Kind::Culling,
            on,
        }
    }

    /// Whether the switch changes the scene or how it is drawn, not the post passes.
    #[must_use]
    pub const fn is_scene(&self) -> bool {
        matches!(self.kind, Kind::Scene | Kind::Culling)
    }
}

/// A number that two keys turn down and up, such as the exposure. It is a parameter of a stage.
#[derive(Clone, Copy, Debug)]
pub struct Dial {
    pub stage: &'static str,
    pub parameter: &'static str,
    pub label: &'static str,
    pub start: f32,
    pub step: f32,
    pub least: f32,
    pub most: f32,
}

/// What a frame draws.
#[derive(Clone, Debug, Default)]
pub struct Scene {
    /// One or more cameras, side by side from the left.
    pub views: Vec<View>,
    pub things: Vec<Thing>,
    pub figures: Vec<Figure>,
    /// Lamps besides the sun, the same for each view.
    pub lights: Vec<Light>,
    /// The pictures that spots shine through, see `Renderer::set_cookies`.
    pub cookies: Vec<Texture>,
    /// Reflection probes, the same for each view.
    pub probes: Vec<Probe>,
    /// With one view: on the left of the line the same picture without probes, on the right with
    /// them.
    pub compare_probes: bool,
    /// Particle effects, each at its own time.
    pub effects: Vec<Play>,
}

/// A particle effect, `time` seconds after it started. Going back in time starts it again.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
    pub effect: Arc<Effect>,
    pub time: f32,
}

/// One small scene that shows a feature.
pub struct Sample {
    /// For `?sample=` and the command line.
    pub name: &'static str,
    pub title: &'static str,
    /// One sentence for the panel and the gallery.
    pub about: &'static str,
    pub toggles: Vec<Toggle>,
    pub dials: Vec<Dial>,
    /// The stage that the split screen compares first.
    pub compare: &'static str,
    /// What the panel says besides, such as a feature that waits for an issue.
    pub notes: Vec<&'static str>,
    /// The built-in stages and those of the sample.
    pub stages: Stages,
    /// The scene at a time in seconds.
    pub scene: fn(&State, f32) -> Scene,
    /// When its picture is taken, in seconds.
    pub key_time: f32,
}

impl Sample {
    /// The stages that can be switched, in their order.
    pub fn stage_ids(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.toggles
            .iter()
            .filter(|t| matches!(t.kind, Kind::Stage))
            .map(|t| t.id)
    }
}

/// What the person chose: switches, dials and the split screen.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub on: BTreeMap<&'static str, bool>,
    pub dials: BTreeMap<(&'static str, &'static str), f32>,
    /// The stage that the split screen compares, if it is on.
    pub split: Option<&'static str>,
    /// Where the line is, from 0 at the left to 1.
    pub split_at: f32,
    /// Turns of the camera around its target, in radians, and how much closer, as a factor.
    pub yaw: f32,
    pub pitch: f32,
    pub zoom: f32,
}

impl State {
    #[must_use]
    pub fn new(sample: &Sample) -> Self {
        Self {
            on: sample.toggles.iter().map(|t| (t.id, t.on)).collect(),
            dials: sample
                .dials
                .iter()
                .map(|d| ((d.stage, d.parameter), d.start))
                .collect(),
            split: None,
            split_at: 0.5,
            yaw: 0.0,
            pitch: 0.0,
            zoom: 1.0,
        }
    }

    #[must_use]
    pub fn is_on(&self, id: &str) -> bool {
        self.on.get(id).copied().unwrap_or(false)
    }

    /// How the renderers cull: as the switch decides, only where the sample has a culling switch
    /// and it is on. Else not at all, as the renderer's default.
    #[must_use]
    pub fn culling(&self, sample: &Sample) -> Culling {
        let on = sample
            .toggles
            .iter()
            .any(|t| matches!(t.kind, Kind::Culling) && self.is_on(t.id));
        if on { Culling::Auto } else { Culling::Off }
    }

    /// Turns the switch with key `n`, from 1. `false` if there is none.
    pub fn flip(&mut self, sample: &Sample, n: usize) -> bool {
        let Some(toggle) = n.checked_sub(1).and_then(|i| sample.toggles.get(i)) else {
            return false;
        };
        let on = self.on.entry(toggle.id).or_default();
        *on = !*on;
        true
    }

    /// Turns dial `n`, from 0, by `steps`, within its limits.
    pub fn turn(&mut self, sample: &Sample, n: usize, steps: f32) {
        if let Some(d) = sample.dials.get(n) {
            let value = self.dials.entry((d.stage, d.parameter)).or_insert(d.start);
            *value = (*value + d.step * steps).clamp(d.least, d.most);
        }
    }

    /// The split screen on with the sample's stage, then each other stage, then off.
    pub fn next_split(&mut self, sample: &Sample) {
        let mut ids: Vec<&'static str> = vec![sample.compare];
        ids.extend(sample.stage_ids().filter(|id| *id != sample.compare));
        self.split = match self.split {
            None => Some(ids[0]),
            Some(now) => {
                let i = ids.iter().position(|id| *id == now);
                i.and_then(|i| ids.get(i + 1)).copied()
            }
        };
    }

    /// The parameters that the dials give a stage.
    #[must_use]
    pub fn given(&self, stage: &str) -> BTreeMap<String, f32> {
        self.dials
            .iter()
            .filter(|((s, _), _)| *s == stage)
            .map(|((_, p), v)| ((*p).to_owned(), *v))
            .collect()
    }

    /// The views of `scene`, turned and moved by the mouse.
    #[must_use]
    pub fn turned(&self, view: View) -> View {
        let from = view.eye - view.target;
        let distance = from.length() / self.zoom;
        let flat = (from.x * from.x + from.z * from.z).sqrt();
        let yaw = from.x.atan2(from.z) + self.yaw;
        let pitch = (from.y.atan2(flat) + self.pitch).clamp(-1.4, 1.4);
        let (sy, cy) = yaw.sin_cos();
        let (sp, cp) = pitch.sin_cos();
        let way = kepler_math::Vec3::new(sy * cp, sp, cy * cp);
        View {
            eye: view.target + way * distance,
            ..view
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kepler_math::Vec3;

    fn sample() -> Sample {
        Sample {
            name: "test",
            title: "Test",
            about: "",
            toggles: vec![
                Toggle::stage("bloom", "Bloom", true),
                Toggle::scene("pictures", "Pictures", false),
                Toggle::stage("tone_map", "Tone map", true),
            ],
            dials: vec![Dial {
                stage: "tone_map",
                parameter: "exposure",
                label: "Exposure",
                start: 1.0,
                step: 0.5,
                least: 0.0,
                most: 2.0,
            }],
            compare: "tone_map",
            notes: vec![],
            stages: Stages::built_in(),
            scene: |_, _| Scene::default(),
            key_time: 0.0,
        }
    }

    #[test]
    fn a_key_flips_its_switch_and_no_other() {
        let s = sample();
        let mut state = State::new(&s);
        assert!(state.is_on("bloom") && !state.is_on("pictures"));
        assert!(state.flip(&s, 2));
        assert!(state.is_on("pictures") && state.is_on("bloom"));
        assert!(state.flip(&s, 1));
        assert!(!state.is_on("bloom"));
        assert!(!state.flip(&s, 0) && !state.flip(&s, 4));
        assert!(!state.is_on("nothing"));
    }

    #[test]
    fn a_dial_stays_within_its_limits() {
        let s = sample();
        let mut state = State::new(&s);
        assert_eq!(state.given("tone_map")["exposure"], 1.0);
        state.turn(&s, 0, 1.0);
        assert_eq!(state.given("tone_map")["exposure"], 1.5);
        state.turn(&s, 0, 9.0);
        assert_eq!(state.given("tone_map")["exposure"], 2.0);
        state.turn(&s, 0, -9.0);
        assert_eq!(state.given("tone_map")["exposure"], 0.0);
        state.turn(&s, 1, 1.0);
        assert!(state.given("bloom").is_empty());
    }

    #[test]
    fn the_split_starts_with_the_sample_stage_then_the_others_then_ends() {
        let s = sample();
        let mut state = State::new(&s);
        let mut seen = vec![];
        for _ in 0..3 {
            state.next_split(&s);
            seen.push(state.split);
        }
        assert_eq!(seen, [Some("tone_map"), Some("bloom"), None]);
    }

    #[test]
    fn turning_keeps_the_distance_and_the_target() {
        let s = sample();
        let mut state = State::new(&s);
        let view = View {
            eye: Vec3::new(0.0, 3.0, 4.0),
            target: Vec3::new(0.0, 1.0, 0.0),
            angle: 1.0,
            to_sun: Vec3::Y,
            shadows: 10.0,
            sight: 100.0,
        };
        let same = state.turned(view);
        assert!((same.eye - view.eye).length() < 1e-5, "{:?}", same.eye);
        state.yaw = 1.0;
        state.pitch = 0.3;
        let turned = state.turned(view);
        let d = |v: View| (v.eye - v.target).length();
        assert!((d(turned) - d(view)).abs() < 1e-4);
        assert!(turned.eye.x > 0.5 && turned.eye.y > view.eye.y);
        state.zoom = 2.0;
        assert!((d(state.turned(view)) - d(view) / 2.0).abs() < 1e-4);
    }
}
