//! Geometry and pictures made in code, so that the samples need no files: spheres with
//! coordinates for pictures, patterns of colour and normal maps from heights.

use kepler_math::{Quat, Transform, Vec3};
use kepler_render::{Figure, Shape, Texture, Thing};
use std::f32::consts::{PI, TAU};
use std::sync::Arc;

/// A sphere of radius one, with U around and V from the top down.
#[derive(Clone, Debug)]
pub struct Sphere {
    pub positions: Arc<[Vec3]>,
    pub uvs: Arc<[[f32; 2]]>,
    pub indices: Arc<[u32]>,
}

impl Sphere {
    /// `around` columns and `down` rows. The seam has its vertices twice, with U 0 and 1.
    #[must_use]
    #[allow(clippy::cast_precision_loss)] // Small numbers.
    pub fn new(around: u32, down: u32) -> Self {
        let mut positions = vec![];
        let mut uvs = vec![];
        for row in 0..=down {
            let v = row as f32 / down as f32;
            let (across, y) = (v * PI).sin_cos();
            for column in 0..=around {
                let u = column as f32 / around as f32;
                let (sin, cos) = (u * TAU).sin_cos();
                positions.push(Vec3::new(across * sin, y, across * cos));
                uvs.push([u, v]);
            }
        }
        let width = around + 1;
        let mut indices = vec![];
        for row in 0..down {
            for column in 0..around {
                let a = row * width + column;
                let b = a + width;
                indices.extend([a, b, a + 1, a + 1, b, b + 1]);
            }
        }
        Self {
            positions: positions.into(),
            uvs: uvs.into(),
            indices: indices.into(),
        }
    }

    /// At `at`, of `radius`, with pictures if there are.
    #[must_use]
    pub fn figure(
        &self,
        at: Vec3,
        radius: f32,
        color: [u8; 3],
        base_color: Option<Texture>,
        normal: Option<Texture>,
    ) -> Figure {
        Figure {
            at: Transform {
                position: at,
                rotation: Quat::IDENTITY,
            },
            scale: radius,
            positions: self.positions.clone(),
            normals: self.positions.clone(),
            indices: self.indices.clone(),
            color,
            uvs: self.uvs.clone(),
            base_color,
            normal,
            material: kepler_render::Material::PLAIN,
            ..Figure::default()
        }
    }
}

/// A plain thing.
#[must_use]
pub fn thing(shape: Shape, position: Vec3, color: [u8; 3]) -> Thing {
    Thing {
        shape,
        at: Transform {
            position,
            rotation: Quat::IDENTITY,
        },
        color,
        squares: false,
        material: kepler_render::Material::PLAIN,
        glow: 0.0,
    }
}

/// A box from `low` to `high`.
#[must_use]
pub fn block(low: Vec3, high: Vec3, color: [u8; 3]) -> Thing {
    let half = (high - low) * 0.5;
    thing(Shape::Box { half }, low + half, color)
}

/// A rod of `radius` from `a` to `b`: a capsule turned from Y to the way between them.
#[must_use]
pub fn rod(a: Vec3, b: Vec3, radius: f32, color: [u8; 3]) -> Thing {
    let way = b - a;
    let length = way.length();
    let along = way.normalized().unwrap_or(Vec3::Y);
    let axis = Vec3::Y.cross(along);
    let rotation = match axis.normalized() {
        Some(axis) => Quat::from_axis_angle(axis, Vec3::Y.dot(along).clamp(-1.0, 1.0).acos()),
        None if along.y < 0.0 => Quat::from_axis_angle(Vec3::X, PI),
        None => Quat::IDENTITY,
    };
    let shape = Shape::Capsule {
        half: (length * 0.5 - radius).max(0.0),
        radius,
    };
    let mut rod = thing(shape, a + way * 0.5, color);
    rod.at.rotation = rotation;
    rod
}

/// A picture of `side` × `side` pixels from a function of U and V, from 0 to 1, to sRGB.
#[must_use]
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub fn picture(side: u32, pixel: impl Fn(f32, f32) -> [u8; 3]) -> Texture {
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let [r, g, b] = pixel(
                (x as f32 + 0.5) / side as f32,
                (y as f32 + 0.5) / side as f32,
            );
            rgba.extend([r, g, b, 255]);
        }
    }
    Texture {
        size: [side, side],
        rgba: rgba.into(),
    }
}

/// A normal map from heights: `height` of U and V, in units of one picture across. X along U, Y
/// against V, as [`Figure::normal`] wants.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From -1..1 to 0..255.
pub fn normal_map(side: u32, height: impl Fn(f32, f32) -> f32) -> Texture {
    let step = 0.5 / side as f32;
    picture(side, |u, v| {
        let du = (height(u + step, v) - height(u - step, v)) / (2.0 * step);
        let dv = (height(u, v + step) - height(u, v - step)) / (2.0 * step);
        // Up the slope along U tilts the normal back along U; V goes down, Y up.
        let n = Vec3::new(-du, dv, 1.0).normalized().unwrap_or(Vec3::Z);
        [n.x, n.y, n.z].map(|c| ((c * 0.5 + 0.5) * 255.0).round() as u8)
    })
}

/// Mixes two sRGB colours.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Between two bytes.
pub fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    std::array::from_fn(|i| (f32::from(a[i]) * (1.0 - t) + f32::from(b[i]) * t).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_triangle_of_the_sphere_faces_outwards() {
        let s = Sphere::new(16, 8);
        let mut faces = 0;
        for t in s.indices.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| s.positions[i as usize]);
            let front = (b - a).cross(c - a);
            // At the poles one triangle of each pair is a line.
            if front.length() < 1e-6 {
                continue;
            }
            assert!(front.dot(a + b + c) > 0.0, "{a:?} {b:?} {c:?}");
            faces += 1;
        }
        assert!(faces >= 16 * 6, "{faces}");
        assert_eq!(s.uvs.len(), s.positions.len());
    }

    #[test]
    fn a_flat_height_is_a_normal_straight_out() {
        let map = normal_map(4, |_, _| 0.3);
        assert!(map.rgba.chunks(4).all(|p| p == [128, 128, 255, 255]));
    }

    #[test]
    fn a_slope_up_along_u_tilts_the_normal_back_along_u() {
        let map = normal_map(4, |u, _| u * 0.5);
        let p = &map.rgba[..4];
        assert!(p[0] < 128 && p[1] == 128 && p[2] > 200, "{p:?}");
        // Up along V, which is down the picture: the normal tilts up.
        let map = normal_map(4, |_, v| v * 0.5);
        assert!(map.rgba[1] > 128, "{:?}", &map.rgba[..4]);
    }

    #[test]
    fn a_rod_reaches_from_one_end_to_the_other() {
        let (a, b) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 2.0));
        for (a, b) in [(a, b), (b, a), (Vec3::ZERO, Vec3::Y), (Vec3::Y, Vec3::ZERO)] {
            let rod = rod(a, b, 0.1, [0; 3]);
            let Shape::Capsule { half, radius } = rod.shape else {
                panic!("a capsule");
            };
            let tip = rod.at.position + rod.at.rotation.rotate(Vec3::Y * (half + radius));
            let near = (tip - a).length().min((tip - b).length());
            assert!(near < 1e-4, "{a:?} {b:?} {tip:?}");
        }
    }

    #[test]
    fn a_picture_has_its_pixels_from_the_top_left() {
        let p = picture(2, |u, v| [(u * 200.0) as u8, (v * 200.0) as u8, 0]);
        assert_eq!(p.size, [2, 2]);
        assert_eq!(&p.rgba[..8], [50, 50, 0, 255, 150, 50, 0, 255]);
        assert_eq!(mix([0, 100, 200], [100, 100, 0], 0.5), [50, 100, 100]);
    }
}
