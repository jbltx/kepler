//! The same room through quality presets that the game defines. The presets wait for #423, so
//! until then this is the room with every stage, and a panel that says so.

use super::occlusion::{SUN, room};
use super::view;
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;

fn scene(_: &State, _: f32) -> Scene {
    Scene {
        views: vec![view(
            Vec3::new(2.2, 3.4, 5.2),
            Vec3::new(-1.0, 0.8, -1.5),
            SUN,
        )],
        things: room(),
        figures: vec![],
        lights: vec![],
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "presets",
        title: "Quality presets",
        about: "Waits for #423: presets that a game defines, with the frame time of each.",
        toggles: vec![
            Toggle::stage("gtao", "GTAO", true),
            Toggle::stage("bloom", "Bloom", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "gtao",
        notes: vec![
            "Until #423 lands, switch the stages by hand. The bench shows each one's cost.",
        ],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}
