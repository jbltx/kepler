use crate::Figure;
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;
use std::f32::consts::{PI, TAU};

/// Where a vertex is, and which way its surface faces: what joints move.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Point {
    pub position: [f32; 3],
    pub normal: [f32; 3],
}

/// The rest of a vertex, which no joint changes: in a buffer of its own, so that a skinned mesh
/// sends it once.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct Paint {
    /// 1 or -1 for the two ends of a capsule. The shader moves them apart along Y, so that one mesh
    /// is right for every capsule. A capsule of length zero is a sphere.
    pub end: f32,
    /// Where it is on the pictures of a [`Figure`](crate::Figure).
    pub uv: [f32; 2],
    /// The same for its pictures that read the second UVs.
    pub uv1: [f32; 2],
    /// Linear, times the color of its thing or figure.
    pub color: [f32; 4],
}

impl Point {
    pub fn new(p: Vec3, n: Vec3) -> Self {
        Self {
            position: [p.x, p.y, p.z],
            normal: [n.x, n.y, n.z],
        }
    }
}

impl Paint {
    /// That of vertex `v` of `figure`.
    pub fn of(figure: &Figure, v: usize) -> Self {
        Self {
            end: 0.0,
            uv: figure.uvs.get(v).copied().unwrap_or_default(),
            uv1: figure.uvs1.get(v).copied().unwrap_or_default(),
            color: figure.colors.get(v).copied().unwrap_or([1.0; 4]),
        }
    }
}

pub(crate) struct Mesh {
    pub points: Vec<Point>,
    pub paint: Vec<Paint>,
    pub indices: Vec<u16>,
}

/// White, without pictures, at this [`Paint::end`].
fn plain(end: f32) -> Paint {
    Paint {
        end,
        uv: [0.0; 2],
        uv1: [0.0; 2],
        color: [1.0; 4],
    }
}

/// From -1 to 1 on each axis.
pub(crate) fn cube() -> Mesh {
    let (mut points, mut paint, mut indices) = (vec![], vec![], vec![]);
    for axis in 0..3 {
        for sign in [1.0, -1.0] {
            let first = u16::try_from(points.len()).expect("24 vertices");
            for [u, v] in [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] {
                let mut position = [0.0; 3];
                position[axis] = sign;
                position[(axis + 1) % 3] = u * sign;
                position[(axis + 2) % 3] = v;
                let mut normal = [0.0; 3];
                normal[axis] = sign;
                points.push(Point { position, normal });
                paint.push(plain(0.0));
            }
            indices.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        }
    }
    Mesh {
        points,
        paint,
        indices,
    }
}

/// A sphere of radius one, cut in two halves at the equator.
pub(crate) fn capsule() -> Mesh {
    const RINGS: u16 = 8;
    const SIDES: u16 = 28;
    let (mut points, mut paint, mut indices) = (vec![], vec![], vec![]);
    for (end, start) in [(1.0, 0.0), (-1.0, PI / 2.0)] {
        for ring in 0..=RINGS {
            let (across, y) = (start + PI / 2.0 * f32::from(ring) / f32::from(RINGS)).sin_cos();
            for side in 0..=SIDES {
                let (z, x) = (TAU * f32::from(side) / f32::from(SIDES)).sin_cos();
                let position = [x * across, y, z * across];
                points.push(Point {
                    position,
                    normal: position,
                });
                paint.push(plain(end));
            }
        }
    }
    let row = SIDES + 1;
    // Also between the two equators: that is the straight part.
    for ring in 0..=2 * RINGS {
        for side in 0..SIDES {
            let a = ring * row + side;
            let b = a + row;
            indices.extend([a, a + 1, b, a + 1, b + 1, b]);
        }
    }
    Mesh {
        points,
        paint,
        indices,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The renderer doesn't draw the back of a triangle, so a wrong one is a hole.
    #[test]
    fn every_triangle_faces_outwards() {
        for (name, mesh) in [("cube", cube()), ("capsule", capsule())] {
            let mut drawn = 0;
            for t in mesh.indices.chunks(3) {
                let [a, b, c] = [t[0], t[1], t[2]].map(|i| {
                    let [x, y, z] = mesh.points[usize::from(i)].position;
                    Vec3::new(x, y + mesh.paint[usize::from(i)].end, z)
                });
                let front = (b - a).cross(c - a);
                // At the poles, one triangle of each pair is a line.
                if front.length() < 1e-6 {
                    continue;
                }
                assert!(front.dot(a + b + c) > 0.0, "{name}: {a:?} {b:?} {c:?}");
                drawn += 1;
            }
            assert!(drawn >= 12, "{name}");
        }
    }

    #[test]
    fn a_normal_has_length_one() {
        for v in cube().points.iter().chain(&capsule().points) {
            let [x, y, z] = v.normal;
            assert!((Vec3::new(x, y, z).length() - 1.0).abs() < 1e-5, "{v:?}");
        }
    }
}
