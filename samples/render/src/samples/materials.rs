//! Spheres in rows: how much light a plain surface gives back, colours from pictures, normal maps,
//! and both, with pictures of roughness and metalness too. Behind them a grid from rough to smooth
//! and from dielectric to metal. The sun turns around them so that the bumps catch the light, and
//! two lamps move over them. They stand in a room open to the sky, which a reflection probe
//! captures once, so that they reflect its walls where they are.

use super::view;
use crate::shapes::{Sphere, block, mix, normal_map, picture};
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::Vec3;
use kepler_render::{Beam, Light, Material, Probe, Texture, Thing};
use std::f32::consts::TAU;
use std::sync::OnceLock;

const COLUMNS: usize = 5;
/// The rows of pictures, at the front.
pub const PICTURE_ROWS: usize = 4;
/// The metalness of each row of the grid, behind them.
pub const METALNESS: [f32; 3] = [0.0, 0.5, 1.0];
/// The roughness of each column of the grid, from rough on the left to smooth on the right.
pub const ROUGHNESS: [f32; COLUMNS] = [1.0, 0.7, 0.45, 0.25, 0.08];
/// The colour of the grid: gold as a metal, an orange plastic as a dielectric.
const GRID: [u8; 3] = [255, 196, 120];
const SIDE: u32 = 256;
const RADIUS: f32 = 0.42;

/// One pattern: the colour of its picture, its heights, and its roughness and metalness, from U
/// and V.
struct Pattern {
    color: fn(f32, f32) -> [u8; 3],
    height: fn(f32, f32) -> f32,
    surface: fn(f32, f32) -> (f32, f32),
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
        // Glazed bricks in rough mortar.
        surface: |u, v| (1.0 - 0.65 * brick(u, v), 0.0),
    },
    Pattern {
        color: |u, v| mix([30, 34, 40], [228, 224, 214], checker(u, v)),
        height: |u, v| {
            let (x, y) = (fract(u * 12.0) - 0.5, fract(v * 6.0) - 0.5);
            (0.5 - x.abs().max(y.abs())) * 0.012
        },
        // Polished dark squares, matt light ones.
        surface: |u, v| (0.15 + 0.6 * checker(u, v), 0.0),
    },
    Pattern {
        color: |u, v| mix([40, 92, 160], [242, 200, 60], dots(u, v)),
        height: |u, v| dots(u, v) * 0.012,
        // Gold dots on blue paint.
        surface: |u, v| (0.6 - 0.35 * dots(u, v), dots(u, v)),
    },
    Pattern {
        color: |u, v| mix([120, 72, 38], [196, 140, 86], rings(u, v)),
        height: |u, v| step(0.0, 0.9, rings(u, v)) * 0.006,
        // Varnished wood.
        surface: |u, v| (0.3 + 0.3 * rings(u, v), 0.0),
    },
    Pattern {
        color: |u, v| mix([30, 120, 110], [150, 220, 200], waves(u, v)),
        height: |u, v| waves(u, v) * 0.006,
        // Copper in the light stripes, worn into the dark ones.
        surface: |u, v| (0.2 + 0.5 * (1.0 - waves(u, v)), waves(u, v)),
    },
];

/// A metallic-roughness picture, as glTF has it: roughness in green, metalness in blue.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0..1 to 0..255.
fn surface_picture(surface: fn(f32, f32) -> (f32, f32)) -> Texture {
    let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
    picture(SIDE, |u, v| {
        let (roughness, metalness) = surface(u, v);
        [0, byte(roughness), byte(metalness)]
    })
}

/// Made once, so that the renderer sends them to the graphics card once.
struct Props {
    sphere: Sphere,
    colors: Vec<Texture>,
    normals: Vec<Texture>,
    surfaces: Vec<Texture>,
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
        surfaces: PATTERNS
            .iter()
            .map(|p| surface_picture(p.surface))
            .collect(),
    })
}

/// Where the sun is at `time`, when it moves.
fn sun(time: f32) -> Vec3 {
    let (s, c) = (time * 0.4).sin_cos();
    Vec3::new(c, 0.9, s)
}

/// Two lamps at `time`: a warm bulb that circles over the grid, and a cool spot that sweeps
/// across the rows of pictures.
pub fn lamps(time: f32) -> [Light; 2] {
    let (s, c) = (time * 0.7).sin_cos();
    let bulb = Light {
        at: place(5, 2) + Vec3::new(2.2 * c, 0.9, 1.2 * s),
        color: [255, 170, 90],
        strength: 1.2,
        reach: 4.0,
        beam: Beam::Around,
        shadows: false,
        cookie: None,
    };
    let spot = Light {
        at: Vec3::new(1.6 * (time * 0.5).sin(), 3.0, 0.0),
        color: [120, 170, 255],
        strength: 4.0,
        reach: 6.0,
        beam: Beam::Cone {
            toward: Vec3::new(0.0, -1.0, 0.2),
            inner: 0.25,
            outer: 0.4,
        },
        shadows: false,
        cookie: None,
    };
    [bulb, spot]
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
            let has_color = color.is_some() && pictures;
            let color = color.filter(|_| pictures);
            let normal = normal.filter(|_| normals);
            let at = place(row, column);
            let mut figure = props.sphere.figure(at, RADIUS, tint, color, normal);
            // The picture says it all, as glTF has it when its factors are 1.
            if has_color {
                figure.material = Material::metal(1.0);
                figure.surface = Some(props.surfaces[column].clone());
            }
            figures.push(figure);
        }
        for (row, metalness) in (PICTURE_ROWS..).zip(METALNESS) {
            let mut figure = props
                .sphere
                .figure(place(row, column), RADIUS, GRID, None, None);
            figure.material = Material {
                roughness: ROUGHNESS[column],
                metalness,
            };
            figures.push(figure);
        }
    }
    let to_sun = if state.is_on("sun") {
        sun(time)
    } else {
        sun(KEY_TIME)
    };
    let mut floor = block(
        Vec3::new(ROOM.0.x, -0.2, ROOM.0.z),
        Vec3::new(ROOM.1.x, 0.0, ROOM.1.z),
        [150, 150, 156],
    );
    floor.squares = true;
    floor.material = Material::dielectric(0.8);
    let mut things = walls();
    things.push(floor);
    let probes = if state.is_on("probes") {
        vec![probe()]
    } else {
        vec![]
    };
    let lights = if state.is_on("lamps") {
        lamps(time).to_vec()
    } else {
        vec![]
    };
    Scene {
        // From the left of the middle, so that the panel hides none of the spheres.
        views: vec![view(
            Vec3::new(-1.2, 5.0, 5.6),
            Vec3::new(-1.2, 0.0, -1.6),
            to_sun,
        )],
        things,
        figures,
        lights,
        probes,
        compare_probes: state.is_on("compare_probes"),
        ..Scene::default()
    }
}

/// The corners of the room: its floor, its walls and the sky above them. Open at the front, where
/// the camera is, and at the top.
pub const ROOM: (Vec3, Vec3) = (Vec3::new(-4.0, 0.0, -6.5), Vec3::new(4.0, 2.5, 3.0));

/// The probe of the room, at its middle. Its light fades a metre outside it.
#[must_use]
pub fn probe() -> Probe {
    Probe::room(ROOM.0, ROOM.1, 1.0)
}

/// The walls, with panels of colour that the spheres reflect.
fn walls() -> Vec<Thing> {
    let (low, high) = ROOM;
    let wall = [200, 196, 188];
    let mut walls = vec![
        block(
            Vec3::new(low.x, low.y, low.z - 0.2),
            Vec3::new(high.x, high.y, low.z),
            wall,
        ),
        block(
            Vec3::new(low.x - 0.2, low.y, low.z),
            Vec3::new(low.x, high.y, high.z),
            wall,
        ),
        block(
            Vec3::new(high.x, low.y, low.z),
            Vec3::new(high.x + 0.2, high.y, high.z),
            wall,
        ),
        // A red and a blue panel on the back wall, a yellow one on the left and a green one on
        // the right.
        block(
            Vec3::new(-3.0, 0.6, low.z),
            Vec3::new(-0.5, 2.0, low.z + 0.05),
            [200, 40, 30],
        ),
        block(
            Vec3::new(0.5, 0.6, low.z),
            Vec3::new(3.0, 2.0, low.z + 0.05),
            [30, 70, 200],
        ),
        block(
            Vec3::new(low.x, 0.6, -5.0),
            Vec3::new(low.x + 0.05, 2.0, -1.0),
            [230, 190, 40],
        ),
        block(
            Vec3::new(high.x - 0.05, 0.6, -5.0),
            Vec3::new(high.x, 2.0, -1.0),
            [40, 170, 80],
        ),
    ];
    for wall in &mut walls {
        wall.material = Material::dielectric(0.6);
    }
    walls
}

/// The sun from the front left, low enough that each bump has a shadow side.
const KEY_TIME: f32 = 2.0;

pub fn sample() -> Sample {
    Sample {
        name: "materials",
        title: "Materials",
        about: "Rows from the front: grey from dark to light, pictures of colour, roughness and metalness, normal maps, both. Behind: rough to smooth, dielectric to metal, reflecting the room and the sky.",
        toggles: vec![
            Toggle::scene("pictures", "Pictures of colour, roughness, metalness", true),
            Toggle::scene("normals", "Normal maps", true),
            Toggle::scene("sun", "The sun turns", true),
            Toggle::scene("lamps", "Two lamps", true),
            Toggle::scene("probes", "A reflection probe of the room", true),
            Toggle::scene(
                "compare_probes",
                "Split: without the probe on the left",
                false,
            ),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "tone_map",
        notes: vec![
            "GGX with roughness and metalness, as glTF has them, lit by the sky made in code.",
            "The probe is captured once, with the sun where it was then.",
        ],
        stages: look::stages(),
        scene,
        key_time: KEY_TIME,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_goes_from_rough_to_smooth_and_from_dielectric_to_metal() {
        let sample = sample();
        let state = State::new(&sample);
        let scene = (sample.scene)(&state, KEY_TIME);
        assert_eq!(
            scene.figures.len(),
            COLUMNS * (PICTURE_ROWS + METALNESS.len())
        );
        let at = |row, column| {
            let p = place(row, column);
            let f = scene.figures.iter().find(|f| f.at.position == p).unwrap();
            f.material
        };
        for (row, metalness) in (PICTURE_ROWS..).zip(METALNESS) {
            for (column, roughness) in ROUGHNESS.iter().enumerate() {
                assert_eq!(
                    at(row, column),
                    Material {
                        roughness: *roughness,
                        metalness
                    }
                );
            }
        }
        assert!(ROUGHNESS.windows(2).all(|w| w[0] > w[1]));
        // The plain row stays plain, the pictures bring their own.
        assert_eq!(at(0, 0), Material::PLAIN);
        assert_eq!(at(1, 0), Material::metal(1.0));
        assert_eq!(scene.lights.len(), 2);
        assert_eq!(scene.probes, [probe()]);
        assert!(!scene.compare_probes);
    }

    /// Every sphere and the floor are inside the probe's box, and the walls on its faces.
    #[test]
    fn the_probe_holds_the_room() {
        let sample = sample();
        let scene = (sample.scene)(&State::new(&sample), KEY_TIME);
        let p = probe();
        let inside = |v: Vec3| {
            v.x >= p.low.x
                && v.y >= p.low.y
                && v.z >= p.low.z
                && v.x <= p.high.x
                && v.y <= p.high.y
                && v.z <= p.high.z
        };
        assert!(scene.figures.iter().all(|f| inside(f.at.position)));
        assert!(inside(p.at));
        for wall in &scene.things {
            let c = wall.at.position;
            assert!(c.x.abs() <= p.high.x + 0.2 && c.z >= p.low.z - 0.2, "{c:?}");
        }
    }

    #[test]
    fn a_surface_picture_has_roughness_in_green_and_metalness_in_blue() {
        let p = surface_picture(|u, _| (u, 1.0 - u));
        let first = &p.rgba[..4];
        let last = &p.rgba[p.rgba.len() - 4..];
        assert_eq!((first[0], first[3], last[0]), (0, 255, 0));
        assert!(first[1] < 5 && first[2] > 250, "{first:?}");
        assert!(last[1] > 250 && last[2] < 5, "{last:?}");
    }

    #[test]
    fn the_lamps_move_and_stay_above_the_spheres() {
        let (a, b) = (lamps(0.0), lamps(1.0));
        for (a, b) in a.iter().zip(&b) {
            assert_ne!(a.at, b.at);
            assert!(a.at.y > RADIUS * 2.0 && b.at.y > RADIUS * 2.0);
        }
    }
}
