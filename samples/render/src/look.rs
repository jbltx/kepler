//! From the switches of a sample to post passes.

use crate::{Kind, Sample, State};
use kepler_render::Error;
use kepler_render::post::{COLOR, Pass, Passes, Stages};

/// The picture before the stage that the split screen compares.
pub const BEFORE: &str = "split_before";

const SPLIT: &str = include_str!("../shaders/split.wgsl");
const OCCLUSION: &str = include_str!("../shaders/occlusion.wgsl");
const INSET: &str = include_str!("../shaders/inset.wgsl");

/// The stages of the samples that are files, as a block would bring them.
pub const STAGE_FILES: [(&str, &str); 6] = [
    (
        "stages/exposure/stage.toml",
        include_str!("../stages/exposure/stage.toml"),
    ),
    (
        "stages/exposure/exposure.wgsl",
        include_str!("../stages/exposure/exposure.wgsl"),
    ),
    (
        "stages/outline/stage.toml",
        include_str!("../stages/outline/stage.toml"),
    ),
    (
        "stages/outline/outline.wgsl",
        include_str!("../stages/outline/outline.wgsl"),
    ),
    (
        "stages/vignette/stage.toml",
        include_str!("../stages/vignette/stage.toml"),
    ),
    (
        "stages/vignette/vignette.wgsl",
        include_str!("../stages/vignette/vignette.wgsl"),
    ),
];

/// The built-in stages and those of the samples.
#[must_use]
pub fn stages() -> Stages {
    Stages::built_in().with_files(STAGE_FILES)
}

/// The passes of the stages that are on, in their order, then those of the switches of
/// [`Kind::End`]. With the split screen, the compared stage runs whether it is on or not, between a
/// copy of the picture before it and a pass that puts both side by side. The stages after it see
/// both halves. `None` if no pass is left.
///
/// # Errors
/// If a stage doesn't exist or a dial names a parameter it doesn't have.
pub fn passes(sample: &Sample, state: &State) -> Result<Option<Passes>, Error> {
    let mut passes = Passes::default();
    for id in sample.stage_ids() {
        let compared = state.split == Some(id);
        if !compared && !state.is_on(id) {
            continue;
        }
        if compared {
            passes.copy(COLOR, BEFORE, 1.0);
        }
        sample.stages.add(&mut passes, id, &state.given(id))?;
        if compared {
            passes.pass(split(state.split_at));
        }
    }
    for toggle in &sample.toggles {
        if let (Kind::End(pass), true) = (toggle.kind, state.is_on(toggle.id)) {
            passes.passes.extend(pass(state));
        }
    }
    Ok((!passes.passes.is_empty()).then_some(passes))
}

/// Left of `at` the picture of [`BEFORE`], right of it the one now.
#[must_use]
pub fn split(at: f32) -> Pass {
    Pass::new("split", SPLIT, "split", COLOR)
        .read("before", BEFORE)
        .read("source", COLOR)
        .values(&[at])
}

/// The occlusion of the stage `gtao` as the picture, if the stage is on.
#[must_use]
pub fn occlusion(state: &State) -> Option<Pass> {
    let shown = state.is_on("gtao") || state.split == Some("gtao");
    shown.then(|| {
        Pass::new("occlusion", OCCLUSION, "show_occlusion", COLOR)
            .read("gtao", "gtao_occlusion")
            .read("source", COLOR)
            .values(&[0.0])
    })
}

/// A zoomed inset in the top right corner, of the middle of the picture.
#[must_use]
pub fn inset(_: &State) -> Option<Pass> {
    Some(
        Pass::new("inset", INSET, "inset", COLOR)
            .read("source", COLOR)
            .values(&[0.5, 0.5, 6.0, 0.4]),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Scene, Toggle};

    fn sample() -> Sample {
        Sample {
            name: "test",
            title: "Test",
            about: "",
            toggles: vec![
                Toggle::stage("bloom", "Bloom", false),
                Toggle::stage("tone_map", "Tone map", true),
                Toggle {
                    id: "inset",
                    label: "Inset",
                    kind: Kind::End(inset),
                    on: false,
                },
            ],
            dials: vec![],
            compare: "bloom",
            notes: vec![],
            stages: stages(),
            scene: |_, _| Scene::default(),
            key_time: 0.0,
        }
    }

    /// The label of each pass without the stage in front.
    fn labels(passes: &Passes) -> Vec<&str> {
        passes
            .passes
            .iter()
            .map(|p| p.label.rsplit(": ").next().unwrap_or_default())
            .collect()
    }

    #[test]
    fn only_the_stages_that_are_on_run_in_their_order() {
        let s = sample();
        let mut state = State::new(&s);
        assert_eq!(labels(&passes(&s, &state).unwrap().unwrap()), ["aces"]);
        state.flip(&s, 1);
        state.flip(&s, 3);
        let all = passes(&s, &state).unwrap().unwrap();
        let all = labels(&all);
        assert_eq!(all.first(), Some(&"bright"));
        assert_eq!(&all[all.len() - 2..], ["aces", "inset"]);
        state.on.values_mut().for_each(|on| *on = false);
        assert!(passes(&s, &state).unwrap().is_none());
    }

    #[test]
    fn the_split_runs_the_compared_stage_between_a_copy_and_the_split() {
        let s = sample();
        let mut state = State::new(&s);
        state.next_split(&s);
        let passes = passes(&s, &state).unwrap().unwrap();
        let all = labels(&passes);
        let copy = all.iter().position(|l| *l == "copy").unwrap();
        let bright = all.iter().position(|l| *l == "bright").unwrap();
        let split = all.iter().position(|l| *l == "split").unwrap();
        let aces = all.iter().position(|l| *l == "aces").unwrap();
        assert!(copy < bright && bright < split && split < aces, "{all:?}");
        assert_eq!(passes.passes[split].values, [0.5]);
    }

    #[test]
    fn a_wrong_dial_is_an_error_that_names_it() {
        let mut s = sample();
        s.dials.push(crate::Dial {
            stage: "tone_map",
            parameter: "brightness",
            label: "",
            start: 1.0,
            step: 1.0,
            least: 0.0,
            most: 1.0,
        });
        let state = State::new(&s);
        let e = passes(&s, &state).unwrap_err().to_string();
        assert!(e.contains("brightness"), "{e}");
    }

    #[test]
    fn the_occlusion_view_needs_its_stage() {
        let s = sample();
        let mut state = State::new(&s);
        assert!(occlusion(&state).is_none());
        state.on.insert("gtao", true);
        assert!(occlusion(&state).is_some());
        state.on.insert("gtao", false);
        state.split = Some("gtao");
        assert!(occlusion(&state).is_some());
    }

    #[test]
    fn every_stage_of_the_samples_has_a_budget() {
        let stages = stages();
        for name in ["exposure", "outline", "vignette"] {
            assert!(stages.budget(name).unwrap() > 0.0, "{name}");
        }
    }
}
