//! A street between tall houses, and crowds in the yards behind them: about two million
//! triangles, nearly all hidden. Culling on the graphics card draws only those that show, so here
//! it pays for its second pass of the scene. The bench measures the frame with it and without.

use super::crowd::{lathe, noise};
use super::view;
use crate::shapes::block;
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Figure, Material, Thing};
use std::f32::consts::TAU;

/// Half the width of the street, from its middle to the front of the houses.
const STREET: f32 = 4.0;
/// From the front of a house to its back, where its yard starts.
const DEPTH: f32 = 1.0;
/// The street runs along Z, from here to [`END`].
const START: f32 = -60.0;
const END: f32 = 26.0;
/// Along the street, each house and the alley after it.
const HOUSE: f32 = 10.0;
const ALLEY: f32 = 2.5;
/// The houses are at least this high.
const LOW: f32 = 10.0;
/// Figures across each yard and along it, and metres between two.
const ACROSS: u16 = 12;
const ALONG: u16 = 56;
const SPACING: f32 = 1.5;
/// Figures on each side of the street, which show.
const WALKING: u16 = 13;
const EYE: Vec3 = Vec3::new(0.0, 1.7, 24.0);
const COLORS: [[u8; 3]; 5] = [
    [200, 70, 60],
    [60, 120, 190],
    [220, 180, 80],
    [80, 150, 90],
    [230, 225, 215],
];

/// A person and a tree, smooth and fine: about 1,700 and 1,000 triangles.
fn meshes() -> [Figure; 2] {
    let person = lathe(
        &[
            (0.0, 1.75),
            (0.06, 1.74),
            (0.1, 1.71),
            (0.12, 1.66),
            (0.125, 1.6),
            (0.11, 1.54),
            (0.06, 1.5),
            (0.06, 1.46),
            (0.17, 1.42),
            (0.2, 1.36),
            (0.18, 1.2),
            (0.15, 1.05),
            (0.17, 0.95),
            (0.16, 0.8),
            (0.13, 0.5),
            (0.1, 0.15),
            (0.12, 0.04),
            (0.12, 0.0),
            (0.0, 0.0),
        ],
        48,
        true,
    );
    let tree = lathe(
        &[
            (0.0, 2.6),
            (0.25, 2.5),
            (0.5, 2.2),
            (0.65, 1.8),
            (0.6, 1.4),
            (0.4, 1.1),
            (0.12, 1.0),
            (0.08, 0.9),
            (0.08, 0.1),
            (0.12, 0.0),
            (0.0, 0.0),
        ],
        48,
        true,
    );
    [person, tree]
}

/// The houses on both sides of the street, with an alley after each.
fn houses() -> Vec<Thing> {
    let mut all = vec![];
    for side in [-1.0_f32, 1.0] {
        let mut z = START;
        let mut i = 0;
        while z < END {
            let end = (z + HOUSE).min(END);
            let high = LOW + noise(i, if side < 0.0 { 11 } else { 12 }) * 8.0;
            let (near, far) = (side * STREET, side * (STREET + DEPTH));
            let shade = 150 + (noise(i, 13) * 70.0) as u8;
            all.push(block(
                Vec3::new(near.min(far), 0.0, z),
                Vec3::new(near.max(far), high, end),
                [shade, shade - 20, shade - 40],
            ));
            z = end + ALLEY;
            i += 1;
        }
    }
    all
}

/// The figures in the yards, then those in the street.
#[must_use]
pub fn figures() -> Vec<Figure> {
    let meshes = meshes();
    let one = |i: u32, x: f32, z: f32| {
        let kind = usize::from(noise(i, 1) < 0.3);
        Figure {
            at: Transform {
                position: Vec3::new(x, 0.0, z),
                rotation: Quat::from_axis_angle(Vec3::Y, noise(i, 4) * TAU),
            },
            scale: 0.85 + noise(i, 7) * 0.3,
            color: COLORS[(noise(i, 5) * 5.0) as usize % 5],
            material: if noise(i, 6) < 0.3 {
                Material::metal(0.3)
            } else {
                Material::PLAIN
            },
            ..meshes[kind].clone()
        }
    };
    let mut all = vec![];
    let mut i = 0;
    for side in [-1.0_f32, 1.0] {
        for along in 0..ALONG {
            for across in 0..ACROSS {
                let x = STREET + DEPTH + 1.5 + f32::from(across) * SPACING;
                let x = side * (x + (noise(i, 2) - 0.5) * 0.5);
                let z = START + 2.0 + f32::from(along) * SPACING + (noise(i, 3) - 0.5) * 0.5;
                all.push(one(i, x, z));
                i += 1;
            }
        }
    }
    for side in [-1.0_f32, 1.0] {
        for along in 0..WALKING {
            let z = -40.0 + f32::from(along) * 4.5 + noise(i, 3) * 2.0;
            all.push(one(i, side * (STREET - 1.0), z));
            i += 1;
        }
    }
    all
}

fn scene(_: &State, _: f32) -> Scene {
    let ground = block(
        Vec3::new(-40.0, -0.2, START - 10.0),
        Vec3::new(40.0, 0.0, END + 10.0),
        [110, 112, 108],
    );
    let mut things = houses();
    things.push(ground);
    let mut look = view(EYE, Vec3::new(0.0, 3.0, -10.0), Vec3::new(0.5, 1.0, 0.2));
    // The shadows of the hidden figures in the yards cost as much without culling as with it.
    look.shadows = 6.0;
    Scene {
        views: vec![look],
        things,
        figures: figures(),
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "street",
        title: "Street",
        about: "1,370 figures, two million triangles, nearly all in yards behind the houses. Culling \
                on the graphics card draws only those that show.",
        toggles: vec![
            // Off, as the renderer's default: on an M1 Max it still costs more than it saves
            // here, see #755.
            Toggle::culling(false),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "fxaa",
        notes: vec!["Culling changes no pixel. The stats show its time and the draw calls."],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Drawer, Kind};
    use kepler_render::{Canvas, Gpu, Shape};

    /// Whether the line from `a` to `b` passes through the box of `thing`.
    fn crosses(a: Vec3, b: Vec3, thing: &Thing) -> bool {
        let Shape::Box { half } = thing.shape else {
            return false;
        };
        let (low, high) = (thing.at.position - half, thing.at.position + half);
        let (mut from, mut to) = (0.0_f32, 1.0_f32);
        for (a, b, low, high) in [
            (a.x, b.x, low.x, high.x),
            (a.y, b.y, low.y, high.y),
            (a.z, b.z, low.z, high.z),
        ] {
            let d = b - a;
            if d.abs() < 1e-9 {
                if a < low || a > high {
                    return false;
                }
                continue;
            }
            let (t0, t1) = ((low - a) / d, (high - a) / d);
            from = from.max(t0.min(t1));
            to = to.min(t0.max(t1));
        }
        from <= to
    }

    fn world(f: &Figure, p: Vec3) -> Vec3 {
        f.at.position + f.at.rotation.rotate(p * f.scale)
    }

    /// The corners of the box around the figure, in the world.
    fn corners(f: &Figure) -> [Vec3; 8] {
        let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
        for &p in f.positions.iter() {
            let p = world(f, p);
            for (k, v) in [p.x, p.y, p.z].into_iter().enumerate() {
                low[k] = low[k].min(v);
                high[k] = high[k].max(v);
            }
        }
        std::array::from_fn(|i| {
            let pick = |bit: usize, low: f32, high: f32| if i & bit == 0 { low } else { high };
            Vec3::new(
                pick(1, low[0], high[0]),
                pick(2, low[1], high[1]),
                pick(4, low[2], high[2]),
            )
        })
    }

    /// One house hides a figure if it lies on the line from the eye to each corner of the
    /// figure's box, and the box is behind the backs of the houses. A house is a box, so the
    /// lines to the corners hit it in a convex set of directions, which holds the directions to
    /// every point in the figure's box. Along each such line the house comes first, as the
    /// line leaves the street before it reaches the yard.
    fn hidden_by(houses: &[Thing], f: &Figure) -> bool {
        let corners = corners(f);
        corners.iter().all(|c| c.x.abs() > STREET + DEPTH)
            && houses
                .iter()
                .any(|h| corners.iter().all(|&c| crosses(EYE, c, h)))
    }

    /// The box around a figure holds all of its mesh: a tree's canopy reaches past its trunk.
    #[test]
    fn the_box_of_a_figure_holds_its_mesh() {
        for f in &figures()[..2 * usize::from(ACROSS)] {
            let [low, .., high] = corners(f);
            for &p in f.positions.iter() {
                let p = world(f, p);
                let inside = |v: f32, low: f32, high: f32| low <= v && v <= high;
                assert!(
                    inside(p.x, low.x, high.x)
                        && inside(p.y, low.y, high.y)
                        && inside(p.z, low.z, high.z),
                    "{p:?} outside {low:?} {high:?}"
                );
            }
        }
    }

    /// Behind a house near an alley, the two points of a tree's trunk can hide while the eye
    /// sees a point of its canopy through the alley. The box of the tree shows it.
    #[test]
    fn a_canopy_in_an_alley_shows() {
        let houses = houses();
        let behind = |p: Vec3| houses.iter().any(|h| crosses(EYE, p, h));
        let tree = |z: f32| Figure {
            at: Transform {
                position: Vec3::new(STREET + DEPTH + 3.0, 0.0, z),
                rotation: Quat::IDENTITY,
            },
            scale: 1.0,
            ..meshes()[1].clone()
        };
        let found = (0..2000).map(|i| START + i as f32 * 0.05).find(|&z| {
            let f = tree(z);
            let trunk = [0.3, 1.0]
                .iter()
                .all(|up| behind(f.at.position + Vec3::new(0.0, up * 1.75, 0.0)));
            let canopy = f.positions.iter().any(|&p| !behind(world(&f, p)));
            trunk && canopy
        });
        let z = found.expect("no tree whose trunk hides and whose canopy shows");
        assert!(!hidden_by(&houses, &tree(z)), "{z}");
    }

    #[test]
    fn the_houses_hide_nearly_all_triangles_and_the_street_shows_some() {
        let houses = houses();
        let hidden = |f: &Figure| hidden_by(&houses, f);
        let all = figures();
        let triangles = |f: &Figure| f.indices.len() as u64 / 3;
        let total: u64 = all.iter().map(triangles).sum();
        let shown: u64 = all.iter().filter(|f| !hidden(f)).map(triangles).sum();
        assert!(total > 2_000_000, "{total}");
        assert!(shown * 10 < total, "{shown} of {total}");
        // Those in the street, and a few through the alleys.
        let walking = usize::from(2 * WALKING);
        assert!(all[all.len() - walking..].iter().all(|f| !hidden(f)));
        assert!(all[..all.len() - walking].iter().any(|f| !hidden(f)));
    }

    /// At the size of the bench, culling turns itself on: each culled batch draws twice, once in
    /// each pass. With the switch off, the frame draws in one.
    #[test]
    fn at_full_hd_culling_turns_itself_on_and_the_switch_turns_it_off() {
        let gpu = Gpu::noop();
        let canvas = Canvas::new(&gpu, crate::bench::SIZE);
        let sample = sample();
        assert!(matches!(sample.toggles[0].kind, Kind::Culling));
        let mut state = State::new(&sample);
        let mut draws = vec![];
        for on in [true, false] {
            state.on.insert("culling", on);
            let mut drawer = Drawer::new(&gpu, Canvas::FORMAT);
            drawer.set(&gpu, &sample, &state);
            drawer.draw(&gpu, &canvas.frame(), &sample, &state, 0.0, None);
            draws.push(drawer.stats().draw_calls);
        }
        assert!(draws[0] > draws[1], "{draws:?}");
    }
}
