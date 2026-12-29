//! The room from two cameras, through the same stages, side by side: a pair of eyes as XR will
//! use (#397), or two cameras far apart. Each view keeps its own history.

use super::occlusion::{SUN, room};
use super::view;
use crate::shapes::thing;
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::Shape;

/// Between two eyes, a bit more than a person's so that the difference shows.
const EYES: f32 = 0.2;

fn scene(state: &State, time: f32) -> Scene {
    let target = Vec3::new(-1.0, 0.8, -1.5);
    let eye = Vec3::new(1.2, 2.2, 3.8);
    let views = if state.is_on("stereo") {
        let right = (target - eye)
            .cross(Vec3::Y)
            .normalized()
            .unwrap_or(Vec3::X);
        [-0.5, 0.5].map(|side| {
            let shift = right * (EYES * side);
            view(eye + shift, target + shift, SUN)
        })
    } else {
        [
            view(eye, target, SUN),
            view(Vec3::new(-0.5, 7.5, 0.5), Vec3::new(-0.5, 0.0, -1.0), SUN),
        ]
    };
    let mut things = room();
    // A ball that circles the table, so that the history of each view has to follow it.
    let (s, c) = (time * 0.8).sin_cos();
    let mut ball = thing(
        Shape::Sphere { radius: 0.25 },
        Vec3::new(c * 1.8, 0.25, s * 1.4),
        [250, 200, 60],
    );
    ball.glow = 4.0;
    things.push(ball);
    Scene {
        views: views.into(),
        things,
        figures: vec![],
        lights: vec![],
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "multiview",
        title: "Two views",
        about: "One scene, two cameras, the same stages. Stereo off shows two far cameras.",
        toggles: vec![
            Toggle::scene("stereo", "Stereo pair of eyes", true),
            Toggle::stage("gtao", "GTAO", true),
            Toggle::stage("bloom", "Bloom", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "gtao",
        notes: vec!["A renderer for each view until one chain draws both, see #449."],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}
