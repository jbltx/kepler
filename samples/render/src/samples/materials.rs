//! Spheres in rows: how much light a plain surface gives back, colours from pictures, normal maps,
//! and both. The sun turns around them so that the bumps catch the light.

use super::view;
use crate::shapes::{Sphere, block, mix, normal_map, picture};
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::Texture;
use std::f32::consts::TAU;
use std::sync::OnceLock;

const COLUMNS: usize = 5;
const SIDE: u32 = 256;
const RADIUS: f32 = 0.42;

/// One pattern: the colour of its picture and its heights, from U and V.
struct Pattern {
    color: fn(f32, f32) -> [u8; 3],
    height: fn(f32, f32) -> f32,
}

fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// A smooth step from 0 at `a` to 1 at `b`.
fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Where a point is inside a brick, from 0 at the mortar to 1 inside.
fn brick(u: f32, v: f32) -> f32 {
    let row = (v * 8.0).floor();
    let x = fract(u * 12.0 + row * 0.5);
    let y = fract(v * 8.0);
    let edge = x.min(1.0 - x).min(y.min(1.0 - y) * 0.75);
    step(0.03, 0.09, edge)
}

fn checker(u: f32, v: f32) -> f32 {
    let n = (u * 12.0).floor() + (v * 6.0).floor();
    if n.rem_euclid(2.0) < 1.0 { 1.0 } else { 0.0 }
}

/// 1 in the middle of each dot, 0 between them.
fn dots(u: f32, v: f32) -> f32 {
    let (x, y) = (fract(u * 16.0) - 0.5, fract(v * 8.0) - 0.5);
    1.0 - step(0.15, 0.4, (x * x + y * y).sqrt())
}

fn rings(u: f32, v: f32) -> f32 {
    fract(v * 9.0 + 0.25 * (u * TAU * 3.0).sin())
}

fn waves(u: f32, v: f32) -> f32 {
    0.5 + 0.5 * (u * TAU * 10.0 + 4.0 * (v * TAU * 2.0).sin()).sin()
}

const PATTERNS: [Pattern; COLUMNS] = [
    Pattern {
        color: |u, v| mix([90, 88, 84], [180, 74, 52], brick(u, v)),
        height: |u, v| brick(u, v) * 0.02,
    },
    Pattern {
        color: |u, v| mix([30, 34, 40], [228, 224, 214], checker(u, v)),
        height: |u, v| {
            let (x, y) = (fract(u * 12.0) - 0.5, fract(v * 6.0) - 0.5);
            (0.5 - x.abs().max(y.abs())) * 0.012
        },
    },
    Pattern {
        color: |u, v| mix([40, 92, 160], [242, 200, 60], dots(u, v)),
        height: |u, v| dots(u, v) * 0.012,
    },
    Pattern {
        color: |u, v| mix([120, 72, 38], [196, 140, 86], rings(u, v)),
        height: |u, v| step(0.0, 0.9, rings(u, v)) * 0.006,
    },
    Pattern {
        color: |u, v| mix([30, 120, 110], [150, 220, 200], waves(u, v)),
        height: |u, v| waves(u, v) * 0.006,
    },
];

/// Made once, so that the renderer sends them to the graphics card once.
struct Props {
    sphere: Sphere,
    colors: Vec<Texture>,
    normals: Vec<Texture>,
}

fn props() -> &'static Props {
    static PROPS: OnceLock<Props> = OnceLock::new();
    PROPS.get_or_init(|| Props {
        sphere: Sphere::new(64, 32),
        colors: PATTERNS.iter().map(|p| picture(SIDE, p.color)).collect(),
        normals: PATTERNS
            .iter()
            .map(|p| normal_map(SIDE, p.height))
            .collect(),
    })
}

/// Where the sun is at `time`, when it moves.
fn sun(time: f32) -> Vec3 {
    let (s, c) = (time * 0.4).sin_cos();
    Vec3::new(c, 0.9, s)
}

/// The middle of the sphere in `row` and `column`. Row 0 is at the front.
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub fn place(row: usize, column: usize) -> Vec3 {
    Vec3::new(
        (column as f32 - 2.0) * 1.1,
        RADIUS,
        (1.5 - row as f32) * 1.1,
    )
}

#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // Small numbers.
fn scene(state: &State, time: f32) -> Scene {
    let props = props();
    let pictures = state.is_on("pictures");
    let normals = state.is_on("normals");
    let mut figures = vec![];
    for column in 0..COLUMNS {
        // From almost black to almost white: how much light it gives back.
        let grey = (24.0 + 220.0 * column as f32 / 4.0) as u8;
        let plain = [grey; 3];
        let color = props.colors[column].clone();
        let normal = props.normals[column].clone();
        let rows = [
            (plain, None, None),
            ([255; 3], Some(color.clone()), None),
            ([235; 3], None, Some(normal.clone())),
            ([255; 3], Some(color), Some(normal)),
        ];
        for (row, (tint, color, normal)) in rows.into_iter().enumerate() {
            let color = color.filter(|_| pictures);
            let normal = normal.filter(|_| normals);
            let at = place(row, column);
            figures.push(props.sphere.figure(at, RADIUS, tint, color, normal));
        }
    }
    let to_sun = if state.is_on("sun") {
        sun(time)
    } else {
        sun(KEY_TIME)
    };
    let mut floor = block(
        Vec3::new(-4.0, -0.2, -4.0),
        Vec3::new(4.0, 0.0, 4.0),
        [150, 150, 156],
    );
    floor.squares = true;
    Scene {
        views: vec![view(
            Vec3::new(0.0, 3.6, 5.6),
            Vec3::new(0.0, 0.2, 0.0),
            to_sun,
        )],
        things: vec![floor],
        figures,
    }
}

/// The sun from the front left, low enough that each bump has a shadow side.
const KEY_TIME: f32 = 2.0;

pub fn sample() -> Sample {
    Sample {
        name: "materials",
        title: "Materials",
        about: "Rows from the front: plain grey from dark to light, colour pictures, normal maps, both.",
        toggles: vec![
            Toggle::scene("pictures", "Colour pictures", true),
            Toggle::scene("normals", "Normal maps", true),
            Toggle::scene("sun", "The sun turns", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "tone_map",
        notes: vec![
            "Roughness and metalness wait for #447: all surfaces shine alike.",
            "One sun lights the scene. More lights wait for #447 too.",
        ],
        stages: look::stages(),
        scene,
        key_time: KEY_TIME,
    }
}
