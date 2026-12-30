//! Area lights: rectangles, discs and tubes, shaded with linearly transformed cosines (LTC).
//!
//! Heitz, Dupuy, Hill and Neubelt (2016) bend a cosine with a 3 × 3 matrix until it looks like
//! the shine of GGX for one roughness and view. A cosine over a polygon integrates in closed
//! form, so the shine over a polygon does too, once the polygon goes through the inverse of the
//! matrix. [`LTC`] holds that inverse for each roughness and view. `area.wgsl` is the shader, and
//! this file the same in Rust, which the tests measure against many samples over each light.
//!
//! - A **rectangle** is its four corners, lit on its front.
//! - A **disc** is the regular octagon of the same area, lit on its front.
//! - A **tube** is the rectangle through its axis, as wide as the tube, that turns to face each
//!   point. Seen from afar, that is what a cylinder shows. Its round ends give no light.
//!
//! The light of a polygon below the horizon of a point is cut as that of a sphere of the same
//! vector form factor would be (Snyder 1996; Hill and Heitz 2017), with no clipping of the
//! polygon.
//!
//! An area light gives out as much light in all as a bulb of the same strength: `4π` times its
//! intensity. A flat one gives it to its front, `4 cos θ` times what the bulb gives along `θ`
//! from its normal, and a tube `4 sin θ / π` times, along `θ` from its axis.

#[cfg(test)]
use crate::brdf::{SMOOTHEST, Surface, reflectance, split_sum};
#[cfg(test)]
use crate::light::Lamp;
#[cfg(test)]
use kepler_math::Vec3;
#[cfg(test)]
use std::f32::consts::PI;

#[cfg(test)]
mod fit;
mod table;
#[cfg(test)]
mod tests;

pub use table::LTC;

/// How many rows and columns [`LTC`] has.
pub const LTC_SIDE: usize = 32;

/// The shape of a [`Lamp`], for the shader.
pub(crate) const POINT: u32 = 0;
pub(crate) const RECTANGLE: u32 = 1;
pub(crate) const DISC: u32 = 2;
pub(crate) const TUBE: u32 = 3;

/// The radius of the octagon whose area is that of a disc of radius 1.
pub(crate) const OCTAGON: f32 = 1.053_907_4;

/// The least size of an area light, in metres: a light of no area would have no finite radiance.
pub const SMALLEST_AREA: f32 = 1e-3;

/// [`LTC`] between its places, as the shader reads it: the inverse of the matrix for a surface of
/// `roughness` seen at `nv`, `[m00, m02, m20, m22]` with `m11` 1 and the rest 0. Its rows are of
/// roughness and its columns of `sqrt(1 - n·v)`.
#[must_use]
pub fn ltc(roughness: f32, nv: f32) -> [f32; 4] {
    #[allow(clippy::cast_precision_loss)] // A small number.
    let last = (LTC_SIDE - 1) as f32;
    let place = |x: f32| {
        let at = x.clamp(0.0, 1.0) * last;
        let low = at.floor().min(last - 1.0);
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // Inside the table.
        (low as usize, at - low)
    };
    let x = (1.0 - nv.clamp(0.0, 1.0)).sqrt();
    let ((row, down), (column, across)) = (place(roughness), place(x));
    let at = |r: usize, c: usize, i: usize| LTC[r][c][i];
    std::array::from_fn(|i| {
        let top = at(row, column, i) + (at(row, column + 1, i) - at(row, column, i)) * across;
        let bottom =
            at(row + 1, column, i) + (at(row + 1, column + 1, i) - at(row + 1, column, i)) * across;
        top + (bottom - top) * down
    })
}

/// The constants of `area.wgsl`, then the file. The table is in the buffer of the BRDF's tables,
/// see [`brdf::wgsl`](crate::brdf::wgsl).
pub(crate) fn wgsl() -> String {
    format!(
        "const LTC_SIDE: u32 = {LTC_SIDE}u;\nconst RECTANGLE: u32 = {RECTANGLE}u;\n\
         const DISC: u32 = {DISC}u;\nconst TUBE: u32 = {TUBE}u;\nconst OCTAGON: f32 = {OCTAGON};\n{}",
        include_str!("area.wgsl")
    )
}

/// The area lights of the scene's shader: `AREA_LIGHTS`, `area_light` and `soft_at`, which
/// `shadow.wgsl` calls. Without them, as for a frame that has none, `area_light` gives nothing and
/// `soft_at` knows nothing, and the shader has none of their code. Their code costs registers
/// even where no area light reaches, so on Apple's GPUs a scene without area lights took half as
/// long again with it.
pub(crate) fn shader(on: bool) -> String {
    if on {
        format!(
            "const AREA_LIGHTS: bool = true;\n{}{}",
            wgsl(),
            include_str!("soft.wgsl")
        )
    } else {
        "const AREA_LIGHTS: bool = false;\n\
         fn area_light(l: Lamp, s: Surface, eye: Seen, world: vec3f) -> vec3f {\n    \
         return vec3f(0.0);\n}\n\
         fn soft_at(v: ShadowView, l: Lamp, start: vec3f, normal: vec3f) -> f32 {\n    \
         return -1.0;\n}\n"
            .to_owned()
    }
}

/// How many sides the drawn disc and tube have.
pub(crate) const ROUND: u32 = 32;

/// The colour of the dark side of a light that shows, sRGB.
pub(crate) const DARK: [u8; 3] = [40; 3];

/// Triangles, counterclockwise from their front, and a normal at each point.
#[derive(Default)]
struct Mesh {
    positions: Vec<kepler_math::Vec3>,
    normals: Vec<kepler_math::Vec3>,
    indices: Vec<u32>,
}

impl Mesh {
    /// A fan around `middle` through `ring`, which goes counterclockwise seen from `facing`, with
    /// its front that way when `front`, or away.
    fn fan(
        &mut self,
        middle: kepler_math::Vec3,
        ring: &[kepler_math::Vec3],
        facing: kepler_math::Vec3,
        front: bool,
    ) {
        let first = u32::try_from(self.positions.len()).expect("a few points");
        let n = u32::try_from(ring.len()).expect("a few points");
        self.positions.push(middle);
        self.positions.extend(ring.iter().map(|&p| middle + p));
        let normal = if front { facing } else { -facing };
        self.normals.resize(self.positions.len(), normal);
        self.indices.extend((0..n).flat_map(|k| {
            let (a, b) = (first + 1 + k, first + 1 + (k + 1) % n);
            if front { [first, a, b] } else { [first, b, a] }
        }));
    }

    /// As a figure: unlit with `emissive` as its own light, or lit and dark without.
    fn figure(self, emissive: Option<[f32; 3]>) -> crate::Figure {
        let lit = emissive.is_none();
        crate::Figure {
            normals: if lit {
                self.normals.into()
            } else {
                vec![kepler_math::Vec3::ZERO; self.positions.len()].into()
            },
            positions: self.positions.into(),
            indices: self.indices.into(),
            color: if lit { DARK } else { [0; 3] },
            emissive: emissive.unwrap_or([0.0; 3]),
            material: crate::Material::dielectric(0.6),
            ..crate::Figure::default()
        }
    }
}

/// The surfaces that show area light `light` when [`Beam::shows`](crate::Beam::shows): first
/// the side that gives light, unlit, black, with the lamp's radiance as its own light, then its
/// dark side, lit as any surface: the back of a rectangle or a disc, a millimetre behind it, or
/// the round ends of a tube. In the world, as [`Lamp`](crate::light::Lamp) has it. None for any
/// other light.
pub(crate) fn surfaces(light: &crate::Light) -> Option<[crate::Figure; 2]> {
    use kepler_math::Vec3;
    if !light.beam.shows() {
        return None;
    }
    let l = crate::light::Lamp::new(light);
    let v3 = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    let (at, toward, across, up) = (v3(l.at), v3(l.toward), v3(l.across), v3(l.up));
    // The back of a flat light, just behind it, where the light gives nothing: in its plane,
    // rounding would let it light its own back.
    let behind = at - toward * SMALLEST_AREA;
    // Around the middle, from `across` toward `up`.
    #[allow(clippy::cast_precision_loss)] // A small number.
    let ring = |across: Vec3, up: Vec3| -> Vec<Vec3> {
        (0..ROUND)
            .map(|k| {
                let (sin, cos) = (k as f32 * std::f32::consts::TAU / ROUND as f32).sin_cos();
                across * cos + up * sin
            })
            .collect()
    };
    let (mut glowing, mut dark) = (Mesh::default(), Mesh::default());
    match l.shape {
        RECTANGLE => {
            let corners = [-across - up, across - up, across + up, up - across];
            glowing.positions = corners.iter().map(|&c| at + c).collect();
            glowing.indices = vec![0, 1, 2, 0, 2, 3];
            dark.positions = corners.iter().map(|&c| behind + c).collect();
            dark.normals = vec![-toward; 4];
            dark.indices = vec![0, 2, 1, 0, 3, 2];
        }
        DISC => {
            let round = ring(across, up);
            glowing.fan(at, &round, toward, true);
            dark.fan(behind, &round, toward, false);
        }
        TUBE => {
            let (side, other, _) = crate::view::axes(toward);
            let round = ring(side * l.radius, other * l.radius);
            let (low, high) = (at - across, at + across);
            glowing.positions = round.iter().map(|&p| low + p).collect();
            glowing.positions.extend(round.iter().map(|&p| high + p));
            glowing.indices = (0..ROUND)
                .flat_map(|k| {
                    let next = (k + 1) % ROUND;
                    [k, next, ROUND + next, k, ROUND + next, ROUND + k]
                })
                .collect();
            // The ends, each facing away from the middle.
            dark.fan(low, &round, toward, false);
            dark.fan(high, &round, toward, true);
        }
        _ => return None,
    }
    Some([glowing.figure(Some(l.color)), dark.figure(None)])
}

/// [`LTC`] row after row, as the buffer of the BRDF's tables ends.
#[must_use]
pub fn table_bytes() -> Vec<u8> {
    bytemuck::cast_slice::<_, u8>(&LTC).to_vec()
}

/// The corners of the polygon of area light `l` seen from `world`, from `world`, and the edge
/// from each to the next. Given apart, so that a small polygon far away keeps its precision.
/// None where the light gives nothing: behind a flat one, or at its middle.
#[cfg(test)]
fn polygon(l: &Lamp, world: Vec3) -> Option<(Vec<Vec3>, Vec<Vec3>)> {
    let v3 = |a: [f32; 3]| Vec3::new(a[0], a[1], a[2]);
    let (at, toward, across, up) = (v3(l.at), v3(l.toward), v3(l.across), v3(l.up));
    let middle = at - world;
    let offsets: Vec<Vec3> = match l.shape {
        RECTANGLE | DISC if middle.dot(toward) >= 0.0 => return None,
        RECTANGLE => vec![-across - up, across - up, across + up, up - across],
        DISC => (0..8u8)
            .map(|k| {
                let a = f32::from(k) * PI / 4.0;
                (across * a.cos() + up * a.sin()) * OCTAGON
            })
            .collect(),
        _ => {
            // Across the axis, toward the point.
            let away = -middle;
            let along = across.normalized().unwrap_or(Vec3::Y);
            let facing = away - along * away.dot(along);
            let wide = along.cross(facing).normalized()? * l.radius;
            vec![-across - wide, across - wide, across + wide, wide - across]
        }
    };
    let n = offsets.len();
    let corners = offsets.iter().map(|&o| middle + o).collect();
    let edges = (0..n).map(|i| offsets[(i + 1) % n] - offsets[i]).collect();
    Some((corners, edges))
}

/// The vector form factor of a polygon seen from the origin: `Σ θᵢ (pᵢ × pᵢ₊₁) / |pᵢ × pᵢ₊₁| / 2π`,
/// with each cross product as `pᵢ × eᵢ`, which a small polygon doesn't lose to rounding.
#[cfg(test)]
fn vector_form_factor(corners: &[Vec3], edges: &[Vec3]) -> Vec3 {
    let mut sum = Vec3::ZERO;
    for (&p, &e) in corners.iter().zip(edges) {
        let q = p + e;
        let lengths = (p.length_squared() * q.length_squared()).sqrt();
        if lengths > 0.0 {
            sum += p.cross(e) * (angle_over_sine(p.dot(q) / lengths) / lengths);
        }
    }
    sum
}

/// `θ / sin θ / 2π` from `cos θ`, as Hill and Heitz fit it (2017). Only sums and products where
/// the cosine is near 1, so that the edges of a small polygon, whose terms nearly cancel, keep
/// their precision on any graphics card, which `atan2` doesn't.
#[cfg(test)]
pub(crate) fn angle_over_sine(cos: f32) -> f32 {
    let y = cos.abs();
    let a = 0.854_398_5 + (0.496_515_5 + 0.014_520_6 * y) * y;
    let b = 3.417_594 + (4.161_672_4 + y) * y;
    let v = a / b;
    if cos > 0.0 {
        v
    } else {
        0.5 / (1.0 - cos * cos).max(1e-7).sqrt() - v
    }
}

/// What a polygon of vector form factor `f` gives a surface of `normal`, as a sphere with the same
/// vector would, cut at the horizon: `∫ cos θ / π` over what lies above it (Snyder 1996).
#[cfg(test)]
fn clipped(f: Vec3, normal: Vec3) -> f32 {
    let length = f.length();
    if length <= 0.0 {
        return 0.0;
    }
    sphere(f.dot(normal) / length, length)
}

/// `∫ cos θ / π` over a cap of `sin² σ` that lies `cos θ` from the normal, cut at the horizon.
#[cfg(test)]
pub(crate) fn sphere(cos: f32, sin2: f32) -> f32 {
    let sin2 = sin2.min(0.9999);
    let cos = cos.clamp(-1.0, 1.0);
    if cos * cos > sin2 {
        return sin2 * cos.max(0.0);
    }
    let sin = (1.0 - cos * cos).sqrt();
    let x = (1.0 / sin2 - 1.0).sqrt();
    let y = (-x * cos / sin).clamp(-1.0, 1.0);
    let s = sin * (1.0 - y * y).sqrt();
    (((cos * y.acos() - x * s) * sin2 + (s / x).atan()) / PI).max(0.0)
}

/// What area light `l` gives a surface `s` at `world` seen from `to_eye`, before its shadows:
/// `area_light` in `area.wgsl`.
#[cfg(test)]
pub(crate) fn shade(l: &Lamp, s: &Surface, to_eye: Vec3, world: Vec3) -> [f32; 3] {
    let Some((corners, edges)) = polygon(l, world) else {
        return [0.0; 3];
    };
    let middle: Vec3 = corners.iter().fold(Vec3::ZERO, |a, &c| a + c);
    let toward = |f: Vec3, middle: Vec3| if f.dot(middle) < 0.0 { -f } else { f };
    // The light that enters and comes out again: a plain cosine.
    let diffuse = toward(vector_form_factor(&corners, &edges), middle);
    let diffuse_share = clipped(diffuse, s.normal);
    let nl = diffuse
        .normalized()
        .map_or(0.0, |d| d.dot(s.normal).clamp(0.0, 1.0));
    // The shine: through the inverse of the matrix, in the frame of the normal and the eye.
    let n = s.normal;
    let nv = n.dot(to_eye).max(1e-4);
    // As the shader: seen straight along the normal, what rounding leaves across it points
    // anywhere, even along the normal.
    let side = to_eye - n * n.dot(to_eye);
    let side = if side.length_squared() < 1e-12 {
        crate::view::axes(n).0
    } else {
        side.normalized().unwrap_or_else(|| crate::view::axes(n).0)
    };
    let across = n.cross(side);
    let [m00, m02, m20, m22] = ltc(s.roughness.max(SMOOTHEST), nv);
    let bend = |p: Vec3| {
        let (x, y, z) = (p.dot(side), p.dot(across), p.dot(n));
        Vec3::new(m00 * x + m02 * z, y, m20 * x + m22 * z)
    };
    let bent: Vec<Vec3> = corners.iter().map(|&c| bend(c)).collect();
    let bent_edges: Vec<Vec3> = edges.iter().map(|&e| bend(e)).collect();
    let shine = toward(vector_form_factor(&bent, &bent_edges), bend(middle));
    let shine_share = clipped(shine, Vec3::Z);
    let [scale, bias] = split_sum(s.roughness, nv);
    let f0 = reflectance(s);
    let shine_left = |cos: f32| {
        let [scale, bias] = split_sum(s.roughness, cos);
        crate::brdf::DIELECTRIC * scale + bias
    };
    let left = (1.0 - shine_left(nv)) / (1.0 - crate::brdf::shine_on_average(s.roughness));
    let entered = left * (1.0 - shine_left(nl)) * (1.0 - s.metalness) * diffuse_share;
    let fade = fade(l, world);
    std::array::from_fn(|i| {
        l.color[i] * fade * ((f0[i] * scale + bias) * shine_share + entered * s.color[i])
    })
}

/// The smooth window of a lamp at `world`, from the middle of the light to its reach.
#[cfg(test)]
pub(crate) fn fade(l: &Lamp, world: Vec3) -> f32 {
    let way = Vec3::new(l.at[0], l.at[1], l.at[2]) - world;
    let near = way.length_squared() / (l.reach * l.reach).max(1e-8);
    let fade = (1.0 - near * near).clamp(0.0, 1.0);
    fade * fade
}
