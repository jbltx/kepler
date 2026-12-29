//! Two stages that aren't in the engine: ink outlines from the edges of depth and normals, and a
//! vignette. Each is a `stage.toml` and a WGSL file in `samples/render/stages`, as a block brings
//! them, and the engine loads them by name.

use super::view;
use crate::shapes::{block, rod, thing};
use crate::{Dial, Sample, Scene, State, Toggle, look};
use kepler_math::{Quat, Vec3};
use kepler_render::Shape;

fn scene(_: &State, time: f32) -> Scene {
    let mut floor = block(
        Vec3::new(-5.0, -0.2, -5.0),
        Vec3::new(5.0, 0.0, 5.0),
        [236, 222, 190],
    );
    floor.squares = true;
    let mut things = vec![floor];
    // Toys: figures made of capsules and balls, a tower of blocks, an arch.
    for (x, color) in [
        (-2.0, [230, 90, 80]),
        (0.0, [90, 160, 230]),
        (2.0, [120, 200, 110]),
    ] {
        let body = Vec3::new(x, 0.75, 0.5);
        things.push(thing(
            Shape::Capsule {
                half: 0.3,
                radius: 0.35,
            },
            body,
            color,
        ));
        things.push(thing(
            Shape::Sphere { radius: 0.28 },
            body + Vec3::Y * 0.9,
            [250, 225, 200],
        ));
        let arm = body + Vec3::Y * 0.25;
        things.push(rod(
            arm + Vec3::X * 0.3,
            arm + Vec3::new(0.8, 0.3, 0.0),
            0.09,
            color,
        ));
    }
    for (i, color) in [[240, 200, 80], [200, 110, 200], [240, 140, 60]]
        .into_iter()
        .enumerate()
    {
        #[allow(clippy::cast_precision_loss)] // Small numbers.
        let y = i as f32 * 0.5;
        let mut cube = block(
            Vec3::new(-3.5, y, -2.0),
            Vec3::new(-3.0, y + 0.5, -1.5),
            color,
        );
        cube.at.rotation = Quat::from_axis_angle(Vec3::Y, 0.3 * y + time * 0.2);
        things.push(cube);
    }
    things.push(block(
        Vec3::new(1.5, 0.0, -2.5),
        Vec3::new(1.9, 1.4, -2.1),
        [180, 180, 200],
    ));
    things.push(block(
        Vec3::new(3.1, 0.0, -2.5),
        Vec3::new(3.5, 1.4, -2.1),
        [180, 180, 200],
    ));
    things.push(block(
        Vec3::new(1.4, 1.4, -2.6),
        Vec3::new(3.6, 1.8, -2.0),
        [160, 160, 190],
    ));
    Scene {
        views: vec![view(
            Vec3::new(0.0, 3.2, 6.0),
            Vec3::new(0.0, 0.8, -0.5),
            Vec3::new(0.6, 1.0, 0.4),
        )],
        things,
        figures: vec![],
        lights: vec![],
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "custom",
        title: "Stages from data",
        about: "Outlines and a vignette that the engine doesn't have: a stage.toml and WGSL each.",
        toggles: vec![
            Toggle::stage("outline", "Outlines (samples/render/stages)", true),
            Toggle::stage("vignette", "Vignette (samples/render/stages)", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![
            Dial {
                stage: "outline",
                parameter: "depth",
                label: "Outline: least jump of depth",
                start: 0.08,
                step: 0.02,
                least: 0.02,
                most: 0.5,
            },
            Dial {
                stage: "vignette",
                parameter: "strength",
                label: "Vignette strength",
                start: 0.6,
                step: 0.1,
                least: 0.0,
                most: 1.0,
            },
        ],
        compare: "outline",
        notes: vec!["Stages::built_in().with_files(..) adds them, as a block's files would."],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}
