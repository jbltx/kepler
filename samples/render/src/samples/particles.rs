//! Sparks from a grinder in a workshop, from the effect document `effects/sparks.toml`,
//! simulated in compute and drawn as billboards. The same document declares what the effect
//! should do in numbers, and a test measures a seeded run against them.

use super::view;
use crate::shapes::{block, rod};
use crate::{Play, Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_vfx::Effect;
use std::sync::{Arc, LazyLock};

/// The document, as an agent or a block would write it.
pub const SPARKS: &str = include_str!("../../effects/sparks.toml");

/// Read once: the document is part of the program.
static EFFECT: LazyLock<Arc<Effect>> =
    LazyLock::new(|| Arc::new(Effect::parse(SPARKS).unwrap_or_else(|e| panic!("{e}"))));

/// The sparks start again this often, in seconds.
pub const EVERY: f32 = 2.5;

const FLOOR: [u8; 3] = [70, 68, 66];
const STEEL: [u8; 3] = [120, 124, 130];
const BENCH: [u8; 3] = [92, 70, 52];

fn scene(state: &State, time: f32) -> Scene {
    let mut things = vec![
        block(Vec3::new(-5.0, -0.2, -5.0), Vec3::new(5.0, 0.0, 5.0), FLOOR),
        block(Vec3::new(-5.0, 0.0, -3.2), Vec3::new(5.0, 3.0, -3.0), FLOOR),
        // A bench to the left, and the grinder's arm that reaches the floor.
        block(Vec3::new(-2.4, 0.0, -1.0), Vec3::new(-1.2, 0.8, 0.0), BENCH),
        rod(
            Vec3::new(-1.2, 0.75, -0.5),
            Vec3::new(-0.1, 0.12, 0.0),
            0.05,
            STEEL,
        ),
    ];
    things.push(block(
        Vec3::new(-0.2, 0.0, -0.2),
        Vec3::new(0.2, 0.08, 0.2),
        STEEL,
    ));
    let effects = if state.is_on("sparks") {
        vec![Play {
            effect: EFFECT.clone(),
            time: time % EVERY,
        }]
    } else {
        vec![]
    };
    Scene {
        views: vec![view(
            Vec3::new(0.6, 1.6, 5.2),
            Vec3::new(0.0, 0.8, 0.0),
            Vec3::new(-0.3, 0.6, 0.5),
        )],
        things,
        effects,
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "particles",
        title: "Particles",
        about: "Sparks from an effect document: compute simulation, billboards, and targets that a seeded run checks.",
        toggles: vec![
            Toggle::stage("exposure", "Exposure", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
            Toggle::scene("sparks", "Sparks", true),
        ],
        dials: vec![],
        compare: "tone_map",
        notes: vec![
            "Particles draw after the post stages, without depth. Soft, lit and bloomed ones wait for #513.",
        ],
        stages: look::stages(),
        scene,
        key_time: 0.5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers that the document promises, from a seeded run, so an agent that changes it
    /// sees what it broke.
    #[test]
    fn the_sparks_meet_their_targets() {
        let report = kepler_vfx::measure(&EFFECT).unwrap();
        let misses = kepler_vfx::check(&EFFECT.targets, &report);
        let misses: Vec<String> = misses.iter().map(ToString::to_string).collect();
        assert!(
            misses.is_empty(),
            "{}\n{}",
            report.summary(),
            misses.join("\n")
        );
        assert_eq!(EFFECT.targets.len(), 8, "every kind of target");
        assert!(
            report.ended && report.duration < EVERY,
            "{}",
            report.summary()
        );
    }
}
