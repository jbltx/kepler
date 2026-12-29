//! A room with corners, pillars, stairs and a table: where ambient occlusion darkens what the sky
//! can't reach. A view shows the occlusion buffer alone.

use super::view;
use crate::shapes::{block, rod, thing};
use crate::{Dial, Kind, Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::{Shape, Thing};

const WALL: [u8; 3] = [214, 208, 196];
const FLOOR: [u8; 3] = [176, 170, 160];
const WOOD: [u8; 3] = [150, 110, 76];

/// The room, open to the front and the right, with its things. Also for other samples.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub fn room() -> Vec<Thing> {
    let mut things = vec![
        block(Vec3::new(-4.0, -0.2, -4.0), Vec3::new(4.0, 0.0, 4.0), FLOOR),
        // Back and left walls, and a low wall on the right.
        block(Vec3::new(-4.0, 0.0, -4.2), Vec3::new(4.0, 3.0, -4.0), WALL),
        block(Vec3::new(-4.2, 0.0, -4.0), Vec3::new(-4.0, 3.0, 4.0), WALL),
        block(Vec3::new(4.0, 0.0, -4.0), Vec3::new(4.2, 0.8, 1.0), WALL),
    ];
    // Pillars along the left wall, a hand away from it.
    for z in [-2.5, 0.0, 2.5] {
        things.push(block(
            Vec3::new(-3.6, 0.0, z - 0.25),
            Vec3::new(-3.1, 3.0, z + 0.25),
            WALL,
        ));
    }
    // Stairs up the back wall.
    for i in 0..6 {
        let i = i as f32;
        things.push(block(
            Vec3::new(1.0 + i * 0.45, 0.0, -4.0),
            Vec3::new(4.0, 0.3 * (i + 1.0), -2.8),
            WALL,
        ));
    }
    // A table, with a ball under it.
    things.push(block(
        Vec3::new(-1.2, 0.75, -0.6),
        Vec3::new(1.2, 0.85, 0.6),
        WOOD,
    ));
    for (x, z) in [(-1.1, -0.5), (1.1, -0.5), (-1.1, 0.5), (1.1, 0.5)] {
        let foot = Vec3::new(x, 0.0, z);
        things.push(rod(foot, foot + Vec3::Y * 0.75, 0.05, WOOD));
    }
    things.push(thing(
        Shape::Sphere { radius: 0.3 },
        Vec3::new(0.2, 0.3, 0.1),
        [190, 70, 60],
    ));
    // Balls in the corner and a crate against the wall.
    things.push(thing(
        Shape::Sphere { radius: 0.5 },
        Vec3::new(-3.5, 0.5, -3.5),
        [80, 120, 190],
    ));
    things.push(block(
        Vec3::new(-2.6, 0.0, -4.0),
        Vec3::new(-1.6, 1.0, -3.0),
        WOOD,
    ));
    things
}

/// The sun high from the front right, so that the room has light and corners.
pub const SUN: Vec3 = Vec3::new(0.5, 1.0, 0.7);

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
        name: "occlusion",
        title: "Ambient occlusion (GTAO)",
        about: "Corners, the feet of pillars, steps and the floor under the table see less of the sky.",
        toggles: vec![
            Toggle::stage("gtao", "GTAO", true),
            Toggle {
                id: "buffer",
                label: "Occlusion buffer alone",
                kind: Kind::End(look::occlusion),
                on: false,
            },
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![
            Dial {
                stage: "gtao",
                parameter: "radius",
                label: "Radius, metres",
                start: 1.0,
                step: 0.25,
                least: 0.25,
                most: 3.0,
            },
            Dial {
                stage: "gtao",
                parameter: "strength",
                label: "Strength",
                start: 1.0,
                step: 0.1,
                least: 0.0,
                most: 1.0,
            },
        ],
        compare: "gtao",
        notes: vec![],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}
