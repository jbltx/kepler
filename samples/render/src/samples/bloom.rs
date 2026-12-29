//! A street at night: lamps, lit windows and a fire, far brighter than the rest. The exposure
//! makes it night, bloom spreads the bright light, and tone mapping keeps its colour where a plain
//! cut turns it white.

use super::view;
use crate::shapes::{block, rod, thing};
use crate::{Dial, Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::{Shape, Thing};

const GROUND: [u8; 3] = [60, 62, 70];
const HOUSE: [u8; 3] = [120, 116, 128];
const WINDOW: [u8; 3] = [255, 190, 110];
const LAMP: [u8; 3] = [255, 236, 200];
const POLE: [u8; 3] = [40, 42, 48];
const LOG: [u8; 3] = [90, 60, 40];

fn glowing(mut thing: Thing, glow: f32) -> Thing {
    thing.glow = glow;
    thing
}

/// The flames and embers of the fire at `time`. Still if the fire doesn't flicker.
#[allow(clippy::cast_precision_loss)] // Small numbers.
fn fire(at: Vec3, time: f32) -> Vec<Thing> {
    let mut flames = vec![];
    for i in 0..7 {
        let i = i as f32;
        let phase = time * (3.0 + i * 0.7) + i * 1.9;
        let flicker = 0.75 + 0.25 * phase.sin();
        let around = Vec3::new((i * 2.4).cos() * 0.18, 0.0, (i * 2.4).sin() * 0.18);
        let height = 0.25 + 0.12 * (i % 3.0) + 0.08 * (phase * 1.3).sin();
        let color = if i < 3.0 {
            [255, 220, 120]
        } else {
            [255, 120, 40]
        };
        let flame = thing(
            Shape::Sphere {
                radius: 0.16 * flicker,
            },
            at + around + Vec3::Y * height,
            color,
        );
        flames.push(glowing(flame, 30.0 * flicker));
    }
    for i in 0..5 {
        let i = i as f32;
        let rise = (time * 0.6 + i * 0.37).fract();
        let ember = thing(
            Shape::Sphere { radius: 0.025 },
            at + Vec3::new(
                (i * 1.7 + time).sin() * 0.3,
                0.5 + rise * 1.8,
                (i * 2.3).cos() * 0.3,
            ),
            [255, 150, 60],
        );
        flames.push(glowing(ember, 40.0 * (1.0 - rise)));
    }
    flames
}

fn lamp(at: Vec3) -> [Thing; 2] {
    let top = at + Vec3::Y * 2.6;
    [
        rod(at, top, 0.05, POLE),
        glowing(thing(Shape::Sphere { radius: 0.16 }, top, LAMP), 40.0),
    ]
}

#[allow(clippy::cast_precision_loss)] // Small numbers.
fn house(things: &mut Vec<Thing>, x: f32, z: f32, floors: u32) {
    let height = 1.6 * floors as f32;
    things.push(block(
        Vec3::new(x - 1.2, 0.0, z - 1.0),
        Vec3::new(x + 1.2, height, z + 1.0),
        HOUSE,
    ));
    for floor in 0..floors {
        for side in [-0.6, 0.6] {
            let y = 0.6 + 1.6 * floor as f32;
            // Some windows are dark, as in any street.
            let lit = (x * 3.0 + y + side).sin() > -0.3;
            let window = block(
                Vec3::new(x + side - 0.25, y, z + 1.0),
                Vec3::new(x + side + 0.25, y + 0.6, z + 1.03),
                if lit { WINDOW } else { [30, 30, 40] },
            );
            things.push(glowing(window, if lit { 6.0 } else { 0.0 }));
        }
    }
}

fn scene(state: &State, time: f32) -> Scene {
    let time = if state.is_on("flicker") {
        time
    } else {
        KEY_TIME
    };
    let mut things = vec![block(
        Vec3::new(-8.0, -0.2, -6.0),
        Vec3::new(8.0, 0.0, 6.0),
        GROUND,
    )];
    house(&mut things, -3.0, -3.0, 2);
    house(&mut things, 0.0, -3.4, 3);
    house(&mut things, 3.0, -3.0, 1);
    things.extend(lamp(Vec3::new(-1.8, 0.0, 0.0)));
    things.extend(lamp(Vec3::new(3.6, 0.0, 0.4)));
    let fire_at = Vec3::new(1.0, 0.0, 1.0);
    for angle in [0.3_f32, 1.9, 3.4] {
        let way = Vec3::new(angle.cos(), 0.0, angle.sin()) * 0.4;
        things.push(rod(
            fire_at - way + Vec3::Y * 0.08,
            fire_at + way + Vec3::Y * 0.08,
            0.07,
            LOG,
        ));
    }
    things.extend(fire(fire_at, time));
    Scene {
        // The moon, low.
        views: vec![view(
            Vec3::new(0.5, 2.4, 7.5),
            Vec3::new(0.3, 1.2, -1.0),
            Vec3::new(-0.4, 0.5, 0.6),
        )],
        things,
        figures: vec![],
        lights: vec![],
        ..Scene::default()
    }
}

const KEY_TIME: f32 = 2.5;

pub fn sample() -> Sample {
    Sample {
        name: "bloom",
        title: "Bloom and HDR",
        about: "Lamps, windows and a fire are many times brighter than the street. The exposure makes it night.",
        toggles: vec![
            Toggle::stage("exposure", "Exposure", true),
            Toggle::stage("bloom", "Bloom", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
            Toggle::scene("flicker", "The fire flickers", true),
        ],
        dials: vec![
            Dial {
                stage: "exposure",
                parameter: "stops",
                label: "Exposure, stops",
                start: -3.0,
                step: 0.5,
                least: -8.0,
                most: 2.0,
            },
            Dial {
                stage: "bloom",
                parameter: "strength",
                label: "Bloom strength",
                start: 0.08,
                step: 0.02,
                least: 0.0,
                most: 0.4,
            },
        ],
        compare: "tone_map",
        notes: vec!["Split: left the light cut at 1, right ACES. Tab compares bloom next."],
        stages: look::stages(),
        scene,
        key_time: KEY_TIME,
    }
}
