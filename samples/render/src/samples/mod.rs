//! The samples, in the order of the gallery.

pub mod antialiasing;
pub mod bloom;
pub mod crowd;
pub mod custom;
pub mod lighting;
pub mod materials;
pub mod multiview;
pub mod occlusion;
pub mod particles;
pub mod presets;
pub mod street;

use crate::Sample;
use kepler_math::Vec3;
use kepler_render::View;

/// Every sample, in the order of the gallery.
#[must_use]
pub fn all() -> Vec<Sample> {
    vec![
        materials::sample(),
        lighting::sample(),
        occlusion::sample(),
        bloom::sample(),
        antialiasing::sample(),
        custom::sample(),
        particles::sample(),
        presets::sample(),
        multiview::sample(),
        crowd::sample(),
        street::sample(),
    ]
}

/// The sample of this name.
///
/// # Errors
/// If there is none, with the names there are.
pub fn find(name: &str) -> Result<Sample, String> {
    let all = all();
    let names: Vec<&str> = all.iter().map(|s| s.name).collect();
    let names = names.join(", ");
    all.into_iter()
        .find(|s| s.name == name)
        .ok_or_else(|| format!("there is no sample `{name}`. There are: {names}"))
}

/// A camera at `eye` that looks at `target`, with the sun from `to_sun`.
#[must_use]
pub fn view(eye: Vec3, target: Vec3, to_sun: Vec3) -> View {
    View {
        eye,
        target,
        angle: 0.9,
        to_sun,
        shadows: 14.0,
        sight: 200.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Kind, State, look};
    use std::collections::BTreeSet;

    #[test]
    fn names_are_unique_and_each_can_be_found() {
        let all = all();
        let names: BTreeSet<&str> = all.iter().map(|s| s.name).collect();
        assert_eq!(names.len(), all.len());
        for name in names {
            assert_eq!(find(name).map(|s| s.name), Ok(name));
        }
        let Err(e) = find("nothing") else {
            panic!("found");
        };
        assert!(e.contains("materials") && e.contains("multiview"), "{e}");
    }

    #[test]
    fn each_sample_compares_one_of_its_stages_and_its_switches_fit_on_keys() {
        for s in all() {
            assert!(s.stage_ids().any(|id| id == s.compare), "{}", s.name);
            assert!(s.toggles.len() <= 9, "{}", s.name);
            for id in s.stage_ids() {
                s.stages.budget(id).unwrap();
            }
            for d in &s.dials {
                assert!(s.stage_ids().any(|id| id == d.stage), "{}", d.label);
                assert!(d.least <= d.start && d.start <= d.most, "{}", d.label);
            }
        }
    }

    /// Each switch, alone and in the split, gives passes that the stages accept.
    #[test]
    fn every_switch_and_split_gives_passes() {
        for s in all() {
            let mut state = State::new(&s);
            look::passes(&s, &state).unwrap();
            for n in 1..=s.toggles.len() {
                state.flip(&s, n);
                look::passes(&s, &state).unwrap();
            }
            for _ in 0..=s.stage_ids().count() {
                state.next_split(&s);
                look::passes(&s, &state).unwrap();
            }
        }
    }

    #[test]
    fn each_scene_has_a_view_and_something_to_see() {
        for s in all() {
            let state = State::new(&s);
            for time in [0.0, s.key_time, 30.0] {
                let scene = (s.scene)(&state, time);
                assert!(!scene.views.is_empty(), "{}", s.name);
                assert!(scene.things.len() + scene.figures.len() > 3, "{}", s.name);
                for t in &scene.things {
                    let p = t.at.position;
                    assert!(p.x.is_finite() && p.y.is_finite() && p.z.is_finite());
                }
            }
            let scenes = s.toggles.iter().filter(|t| matches!(t.kind, Kind::Scene));
            for t in scenes {
                let mut flipped = state.clone();
                flipped.on.insert(t.id, !t.on);
                let (a, b) = ((s.scene)(&state, 1.0), (s.scene)(&flipped, 1.0));
                let same = a.things == b.things
                    && a.figures == b.figures
                    && a.views == b.views
                    && a.lights == b.lights
                    && a.probes == b.probes
                    && a.compare_probes == b.compare_probes
                    && a.effects == b.effects;
                assert!(!same, "{}: `{}` changes nothing", s.name, t.id);
            }
        }
    }
}
