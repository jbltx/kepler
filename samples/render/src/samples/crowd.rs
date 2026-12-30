//! A field of 1,600 figures made from three meshes: pawns, trees and balls in many colours and
//! sizes. Figures with the same mesh and look share one instanced draw, so the frame draws a few
//! calls instead of one for each figure.

use super::view;
use crate::shapes::block;
use crate::{Sample, Scene, State, Toggle, look};
use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Figure, Material};
use std::f32::consts::TAU;

/// Figures along each side of the field.
pub const SIDE: u16 = 40;
/// Metres between two figures.
const SPACING: f32 = 1.5;
const COLORS: [[u8; 3]; 6] = [
    [200, 60, 50],
    [60, 140, 200],
    [230, 190, 70],
    [90, 170, 90],
    [170, 100, 190],
    [235, 235, 230],
];

/// A ring of a [`lathe`]: radius and height, out and up across the profile, and whether it joins
/// the next.
type Ring = ((f32, f32), (f32, f32), bool);

/// A mesh turned around Y from `profile`, pairs of radius and height from the top down: the first
/// and last at radius zero close it. Smooth along the profile, or with an edge at each point.
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub(super) fn lathe(profile: &[(f32, f32)], around: u32, smooth: bool) -> Figure {
    let last = profile.len() - 1;
    // Across the profile from `(r0, y0)` to `(r1, y1)`: out and up.
    let across = |(r0, y0): (f32, f32), (r1, y1): (f32, f32)| {
        let (dr, dy) = (r1 - r0, y1 - y0);
        let length = dr.hypot(dy).max(1e-6);
        (-dy / length, dr / length)
    };
    // Each ring of vertices, and whether it joins the next.
    let rings: Vec<Ring> = if smooth {
        (0..=last)
            .map(|i| {
                let near = (profile[i.saturating_sub(1)], profile[(i + 1).min(last)]);
                (profile[i], across(near.0, near.1), i < last)
            })
            .collect()
    } else {
        profile
            .windows(2)
            .flat_map(|w| {
                let normal = across(w[0], w[1]);
                [(w[0], normal, true), (w[1], normal, false)]
            })
            .collect()
    };
    let mut positions = vec![];
    let mut normals = vec![];
    for &((r, y), (out, up), _) in &rings {
        for column in 0..=around {
            let (sin, cos) = (column as f32 / around as f32 * TAU).sin_cos();
            positions.push(Vec3::new(r * sin, y, r * cos));
            normals.push(Vec3::new(out * sin, up, out * cos));
        }
    }
    let width = around + 1;
    let mut indices = vec![];
    for (row, _) in (0..).zip(&rings).filter(|(_, ring)| ring.2) {
        for column in 0..around {
            let a = row * width + column;
            let b = a + width;
            indices.extend([a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    Figure {
        positions: positions.into(),
        normals: normals.into(),
        indices: indices.into(),
        ..Figure::default()
    }
}

/// The three meshes: a pawn, a tree and a ball.
fn meshes() -> [Figure; 3] {
    let pawn = lathe(
        &[
            (0.0, 1.0),
            (0.12, 0.97),
            (0.17, 0.88),
            (0.12, 0.78),
            (0.08, 0.72),
            (0.14, 0.66),
            (0.1, 0.6),
            (0.14, 0.2),
            (0.24, 0.12),
            (0.26, 0.0),
            (0.0, 0.0),
        ],
        16,
        false,
    );
    let tree = lathe(
        &[
            (0.0, 1.4),
            (0.3, 0.9),
            (0.16, 0.9),
            (0.4, 0.4),
            (0.07, 0.4),
            (0.07, 0.0),
            (0.0, 0.0),
        ],
        12,
        false,
    );
    let ball = lathe(
        &(0..=8)
            .map(|i| {
                let a = f32::from(u8::try_from(i).expect("small")) / 8.0 * std::f32::consts::PI;
                (a.sin() * 0.3, 0.3 + a.cos() * 0.3)
            })
            .collect::<Vec<_>>(),
        16,
        true,
    );
    [pawn, tree, ball]
}

/// A number from 0 to 1 that looks random, the same for each `i` and `salt`.
pub(super) fn noise(i: u32, salt: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ salt.wrapping_mul(0x85EB_CA6B);
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    #[allow(clippy::cast_precision_loss)] // A fraction.
    let fraction = (x >> 8) as f32 / (1 << 24) as f32;
    fraction
}

/// Each figure of the field, from the three meshes, at `time` if they turn.
#[must_use]
pub fn figures(time: f32) -> Vec<Figure> {
    let meshes = meshes();
    let half = f32::from(SIDE - 1) * SPACING * 0.5;
    let mut all = Vec::with_capacity(usize::from(SIDE) * usize::from(SIDE));
    for row in 0..SIDE {
        for column in 0..SIDE {
            let i = u32::from(row) * u32::from(SIDE) + u32::from(column);
            let kind = (noise(i, 1) * 3.0) as usize % 3;
            let x = f32::from(column) * SPACING - half + (noise(i, 2) - 0.5) * 0.6;
            let z = f32::from(row) * SPACING - half + (noise(i, 3) - 0.5) * 0.6;
            let turn = noise(i, 4) * TAU + time * 0.5;
            let color = COLORS[(noise(i, 5) * 6.0) as usize % 6];
            let shiny = noise(i, 6) < 0.3;
            all.push(Figure {
                at: Transform {
                    position: Vec3::new(x, 0.0, z),
                    rotation: Quat::from_axis_angle(Vec3::Y, turn),
                },
                scale: 0.8 + noise(i, 7) * 0.6,
                color,
                material: if shiny {
                    Material::metal(0.3)
                } else {
                    Material::PLAIN
                },
                ..meshes[kind].clone()
            });
        }
    }
    all
}

fn scene(state: &State, time: f32) -> Scene {
    let time = if state.is_on("turn") { time } else { 0.0 };
    let half = f32::from(SIDE) * SPACING * 0.5 + 2.0;
    let ground = block(
        Vec3::new(-half, -0.2, -half),
        Vec3::new(half, 0.0, half),
        [120, 125, 115],
    );
    Scene {
        views: vec![view(
            Vec3::new(0.0, 14.0, 34.0),
            Vec3::new(0.0, 0.0, 4.0),
            Vec3::new(0.4, 1.0, 0.3),
        )],
        things: vec![ground],
        figures: figures(time),
        ..Scene::default()
    }
}

pub fn sample() -> Sample {
    Sample {
        name: "crowd",
        title: "Crowd",
        about: "1,600 figures from three meshes. Figures with the same mesh and look share one \
                instanced draw: 3 calls instead of 1,600.",
        toggles: vec![
            Toggle::scene("turn", "The figures turn", false),
            Toggle::stage("gtao", "GTAO", true),
            Toggle::stage("tone_map", "Tone mapping (ACES)", true),
            Toggle::stage("fxaa", "FXAA", true),
        ],
        dials: vec![],
        compare: "gtao",
        notes: vec!["GPU culling and indirect draws follow, see #507."],
        stages: look::stages(),
        scene,
        key_time: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn every_triangle_faces_outwards_and_each_normal_has_length_one() {
        for mesh in meshes() {
            let mut faces = 0;
            for t in mesh.indices.chunks(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.positions[i as usize]);
                let front = (b - a).cross(c - a);
                // Where the profile meets the axis, one triangle of each pair is a line.
                if front.length() < 1e-6 {
                    continue;
                }
                let middle = (a + b + c) * (1.0 / 3.0);
                let normal = [t[0], t[1], t[2]]
                    .map(|i| mesh.normals[i as usize])
                    .into_iter()
                    .fold(Vec3::ZERO, |s, n| s + n);
                assert!(front.dot(normal) > 0.0, "{a:?} {b:?} {c:?}");
                // Away from the axis, also outwards.
                let out = Vec3::new(middle.x, 0.0, middle.z);
                if out.length() > 0.05 && front.y.abs() < front.length() * 0.5 {
                    assert!(front.dot(out) > 0.0, "{a:?} {b:?} {c:?}");
                }
                faces += 1;
            }
            assert!(faces > 50, "{faces}");
            for n in mesh.normals.iter() {
                assert!((n.length() - 1.0).abs() < 1e-3, "{n:?}");
            }
        }
    }

    #[test]
    fn the_field_has_each_mesh_many_times_and_shares_their_buffers() {
        let all = figures(0.0);
        assert_eq!(all.len(), usize::from(SIDE) * usize::from(SIDE));
        let meshes: Vec<&Arc<[u32]>> = all.iter().fold(vec![], |mut seen, f| {
            if !seen.iter().any(|s| Arc::ptr_eq(s, &f.indices)) {
                seen.push(&f.indices);
            }
            seen
        });
        assert_eq!(meshes.len(), 3);
        for mesh in meshes {
            let count = all.iter().filter(|f| Arc::ptr_eq(&f.indices, mesh)).count();
            assert!(count > 400, "{count}");
        }
        // They turn only with time.
        assert_ne!(all[0].at.rotation, figures(1.0)[0].at.rotation);
    }
}
