//! Thin wires, a fence and black and white edges against a bright sky: what shows the steps of
//! edges. An inset zooms into the middle, each pixel a square.

use super::view;
use crate::shapes::{block, rod};
use crate::{Kind, Sample, Scene, State, Toggle, look};
use kepler_math::{Quat, Vec3};
use kepler_render::Thing;

const WIRE: [u8; 3] = [20, 20, 24];
const WOOD: [u8; 3] = [120, 90, 60];

#[allow(clippy::cast_precision_loss)] // Small numbers.
fn scene(state: &State, time: f32) -> Scene {
    let turn = if state.is_on("turn") {
        time * 0.05
    } else {
        KEY_TIME * 0.05
    };
    let mut things: Vec<Thing> = vec![block(
        Vec3::new(-8.0, -0.2, -8.0),
        Vec3::new(8.0, 0.0, 8.0),
        [110, 140, 90],
    )];
    // Two poles with wires between them, which sag a bit.
    let (a, b) = (Vec3::new(-4.0, 0.0, -2.0), Vec3::new(4.0, 0.0, -2.5));
    things.push(rod(a, a + Vec3::Y * 4.0, 0.08, WOOD));
    things.push(rod(b, b + Vec3::Y * 4.0, 0.08, WOOD));
    for (i, height) in [3.9, 3.6, 3.3].into_iter().enumerate() {
        let mut last = a + Vec3::Y * height;
        for step in 1..=16 {
            let t = step as f32 / 16.0;
            let sag = 0.4 * 4.0 * t * (1.0 - t) + i as f32 * 0.05;
            let next = a + (b - a) * t + Vec3::Y * (height - sag);
            things.push(rod(last, next, 0.012, WIRE));
            last = next;
        }
    }
    // A fence of thin pickets.
    for i in 0..30 {
        let x = -4.5 + i as f32 * 0.3;
        things.push(block(
            Vec3::new(x, 0.0, 0.6),
            Vec3::new(x + 0.04, 1.1, 0.64),
            [235, 235, 230],
        ));
    }
    things.push(block(
        Vec3::new(-4.5, 0.8, 0.64),
        Vec3::new(4.5, 0.86, 0.68),
        [235, 235, 230],
    ));
    // Black and white tiles, turned so that their edges are almost straight.
    let tiles = Quat::from_axis_angle(Vec3::Y, 0.12 + turn);
    for x in 0..8 {
        for z in 0..4 {
            let dark = (x + z) % 2 == 0;
            let low = Vec3::new(x as f32 * 0.5 - 2.0, 0.0, z as f32 * 0.5 + 1.5);
            let mut tile = block(
                low,
                low + Vec3::new(0.5, 0.02, 0.5),
                if dark { [10, 10, 10] } else { [250, 250, 250] },
            );
            tile.at.position = tiles.rotate(tile.at.position);
            tile.at.rotation = tiles;
            things.push(tile);
        }
    }
    // A thin mast in the middle of the picture, where the inset looks, with its stays.
    let mast = Vec3::new(0.3, 0.0, -1.0);
    let top = mast + Vec3::Y * 3.2;
    things.push(rod(mast, top, 0.02, WIRE));
    for angle in [0.4_f32, 2.5, 4.5] {
        let foot = mast + Vec3::new(angle.cos(), 0.0, angle.sin()) * 1.6;
        things.push(rod(top, foot, 0.006, WIRE));
    }
    Scene {
        views: vec![view(
            Vec3::new(0.0, 1.8, 6.5),
            Vec3::new(0.2, 1.75, -1.0),
            Vec3::new(0.3, 1.0, 0.5),
        )],
        things,
        figures: vec![],
        lights: vec![],
        ..Scene::default()
    }
}

const KEY_TIME: f32 = 0.0;

pub fn sample() -> Sample {
    Sample {
        name: "antialiasing",
        title: "Anti-aliasing",
        about: "Wires, pickets and tiles. FXAA smooths the steps that the 4 samples of MSAA leave.",
        toggles: vec![
            Toggle::stage("fxaa", "FXAA", true),
            Toggle {
                id: "inset",
                label: "Zoomed inset",
                kind: Kind::End(look::inset),
                on: true,
            },
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::scene("turn", "The tiles turn", false),
        ],
        dials: vec![],
        compare: "fxaa",
        notes: vec!["MSAA: the renderer always draws 4 samples. A switch waits for #448."],
        stages: look::stages(),
        scene,
        key_time: KEY_TIME,
    }
}
