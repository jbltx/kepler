//! Lights as the shader reads them, which of them a frame keeps, and the colour of a black body.

use crate::{Beam, Light};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;

/// The most [`Light`]s that a frame has. See [`Renderer::set_lights`](crate::Renderer::set_lights).
pub const LIGHTS: usize = 1024;

/// A [`Light`] for the shader. 96 bytes, as `Lamp` in `cluster.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Lamp {
    pub at: [f32; 3],
    pub reach: f32,
    /// Linear, times the strength and π, as the sun is.
    pub color: [f32; 3],
    /// The cone: `offset - chord * scale`, between 0 and 1, then squared, as glTF's
    /// KHR_lights_punctual has it. `chord` is the squared distance between `toward` and the way
    /// from the lamp, `4 sin²(angle / 2)`: the cosine of a small angle is too near 1 for f32, so
    /// the cone compares chords, not cosines. With 0 and 1 it lights all around. See
    /// [`Lamp::cone`].
    pub scale: f32,
    /// Where the light goes: the axis of a cone, or the way of a parallel light.
    pub toward: [f32; 3],
    pub offset: f32,
    /// Of the outer angle of a cone, for culling. A bulb has the cosine -1: all around.
    pub cos_outer: f32,
    pub sin_outer: f32,
    /// The first of its views in the atlas, with [`CUBE`](crate::shadow::CUBE) for the six of a
    /// cube, or [`NONE`](crate::shadow::NONE). See [`Plan`](crate::shadow::Plan).
    pub shadow: u32,
    /// The layer of its cookie, or [`NONE`](crate::shadow::NONE).
    pub cookie: u32,
    /// Of an area light: half of it along its width, or along its axis for a tube.
    pub across: [f32; 3],
    /// [`POINT`](crate::area::POINT), or the shape of an area light.
    pub shape: u32,
    /// Of a rectangle or a disc: half of it along its height.
    pub up: [f32; 3],
    /// Of a disc or a tube.
    pub radius: f32,
}

impl Lamp {
    pub fn new(light: &Light) -> Self {
        let strength = light.strength.max(0.0) * std::f32::consts::PI;
        let color = light.color.map(|c| linear(c) * strength);
        let at = [light.at.x, light.at.y, light.at.z];
        let reach = light.reach.max(0.0);
        let point = |toward: Vec3, scale, offset, cos_outer, sin_outer| Self {
            at,
            reach,
            color,
            scale,
            toward: [toward.x, toward.y, toward.z],
            offset,
            cos_outer,
            sin_outer,
            shadow: crate::shadow::NONE,
            cookie: crate::shadow::NONE,
            across: [0.0; 3],
            shape: crate::area::POINT,
            up: [0.0; 3],
            radius: 0.0,
        };
        match light.beam {
            Beam::Around => point(Vec3::Y, 0.0, 1.0, -1.0, 0.0),
            Beam::Parallel { toward } => {
                point(toward.normalized().unwrap_or(-Vec3::Y), 0.0, 1.0, -1.0, 0.0)
            }
            Beam::Cone {
                toward,
                inner,
                outer,
            } => {
                let outer = outer.clamp(0.0, std::f32::consts::PI);
                let (sin_outer, cos_outer) = outer.sin_cos();
                let inner = chord(inner.clamp(0.0, outer));
                let outer = chord(outer);
                let width = outer - inner;
                let (scale, offset) = if width > 0.0 && (1.0 / width).is_finite() {
                    let scale = 1.0 / width;
                    (scale, outer * scale)
                } else {
                    hard(outer)
                };
                point(
                    toward.normalized().unwrap_or(-Vec3::Y),
                    scale,
                    offset,
                    cos_outer,
                    sin_outer,
                )
            }
            beam => Self::area(beam, point(Vec3::Y, 0.0, 1.0, -1.0, 0.0)),
        }
    }

    /// `lamp` as the area light of `beam`: its shape, and the radiance that gives out as much
    /// light in all as the bulb `lamp` is, `4π` times its intensity.
    fn area(beam: Beam, mut lamp: Self) -> Self {
        let size = |x: f32| x.max(crate::area::SMALLEST_AREA);
        let arr = |v: Vec3| [v.x, v.y, v.z];
        let pi = std::f32::consts::PI;
        // What its radiance is, times the intensity of the bulb: 4π over the power of a
        // radiance of 1.
        let per_intensity = match beam {
            Beam::Rectangle {
                toward,
                across,
                size: [w, h],
                ..
            } => {
                let (w, h) = (size(w), size(h));
                let toward = toward.normalized().unwrap_or(-Vec3::Y);
                // Along the way, rounding leaves a part across it that is tiny but not zero, and
                // wrong: only one of more than a thousandth of `across` counts.
                let flat = across - toward * across.dot(toward);
                let across = (flat.length_squared() > 1e-6 * across.length_squared())
                    .then(|| flat.normalized())
                    .flatten()
                    .unwrap_or_else(|| crate::view::axes(toward).0);
                lamp.shape = crate::area::RECTANGLE;
                lamp.toward = arr(toward);
                lamp.across = arr(across * (w / 2.0));
                lamp.up = arr(toward.cross(across) * (h / 2.0));
                // A flat light of area A gives out π A.
                4.0 / (w * h)
            }
            Beam::Disc { toward, radius, .. } => {
                let r = size(radius);
                let toward = toward.normalized().unwrap_or(-Vec3::Y);
                let (across, up, _) = crate::view::axes(toward);
                lamp.shape = crate::area::DISC;
                lamp.toward = arr(toward);
                lamp.across = arr(across * r);
                lamp.up = arr(up * r);
                lamp.radius = r;
                4.0 / (pi * r * r)
            }
            Beam::Tube {
                along,
                length,
                radius,
                ..
            } => {
                let (length, r) = (size(length), size(radius));
                let along = along.normalized().unwrap_or(Vec3::X);
                lamp.shape = crate::area::TUBE;
                lamp.toward = arr(along);
                lamp.across = arr(along * (length / 2.0));
                lamp.radius = r;
                // The rectangle that faces each point, 2 r by its length, gives out
                // 2 r L π² in all.
                2.0 / (pi * r * length)
            }
            _ => 1.0,
        };
        lamp.color = lamp.color.map(|c| c * per_intensity);
        lamp
    }

    /// How much of its light the cone gives along `from_light`, a unit vector from the lamp, before
    /// it is squared. As `lamp` in `shader.wgsl` has it.
    #[cfg(test)]
    pub fn cone(&self, from_light: Vec3) -> f32 {
        let off = Vec3::new(self.toward[0], self.toward[1], self.toward[2]) - from_light;
        (self.offset - off.dot(off) * self.scale).clamp(0.0, 1.0)
    }
}

/// The squared chord between two unit vectors `angle` apart: `2 - 2 cos(angle)`, without the
/// loss of a cosine near 1.
fn chord(angle: f32) -> f32 {
    let half = 2.0 * (angle / 2.0).sin();
    half * half
}

/// The scale and offset of a cone of no width, out to the chord `outer`: full up to it, and dark
/// one step of f32 beyond. A power of two puts `outer * scale` between 2^23 and 2^24, where f32
/// holds each integer, so that the offset is exact.
fn hard(outer: f32) -> (f32, f32) {
    // A cone narrower than 2^-50 rad is a hard edge at 2^-100.
    let outer = outer.max(2f32.powi(-100));
    #[allow(clippy::cast_possible_wrap)] // The exponent of an f32 has 8 bits.
    let exponent = (outer.to_bits() >> 23) as i32 - 127;
    #[allow(clippy::cast_sign_loss)] // 23 - exponent lies between 21 and 123.
    let scale = f32::from_bits(((23 - exponent + 127) as u32) << 23);
    (scale, outer * scale + 1.0)
}

/// From sRGB, as the shader turns colours into light.
pub(crate) fn linear(c: u8) -> f32 {
    (f32::from(c) / 255.0).powf(2.2)
}

/// The lamps of a frame, and how many of them at the start are parallel. See [`chosen`].
pub(crate) fn lamps(lights: &[Light], eye: Vec3) -> (Vec<Lamp>, usize) {
    let (given, parallel) = chosen(lights, eye);
    (
        given.iter().map(|&i| Lamp::new(&lights[i])).collect(),
        parallel,
    )
}

/// Which of `lights` a frame has, by their index, and how many of them at the start are
/// parallel. Those that give no light are left out. Then every parallel light, and the lights
/// nearest to `eye` up to [`LIGHTS`] in all: a cluster that is full keeps the nearest, which
/// light what one sees best. A tie keeps the order given.
pub(crate) fn chosen(lights: &[Light], eye: Vec3) -> (Vec<usize>, usize) {
    let gives = |l: &Light| {
        l.strength > 0.0
            && l.strength.is_finite()
            && l.color != [0; 3]
            && match l.beam {
                Beam::Parallel { toward } => toward.is_finite(),
                _ => l.reach > 0.0 && l.at.is_finite(),
            }
    };
    let parallel = |l: &Light| matches!(l.beam, Beam::Parallel { .. });
    let mut given: Vec<usize> = (0..lights.len())
        .filter(|&i| gives(&lights[i]) && parallel(&lights[i]))
        .take(LIGHTS)
        .collect();
    let first = given.len();
    let mut near: Vec<usize> = (0..lights.len())
        .filter(|&i| gives(&lights[i]) && !parallel(&lights[i]))
        .collect();
    let far = |i: usize| (lights[i].at - eye).length_squared();
    near.sort_by(|&a, &b| far(a).total_cmp(&far(b)));
    given.extend(near.into_iter().take(LIGHTS - first));
    (given, first)
}

/// The colour of a black body at `kelvin`, in sRGB, its brightest part 255: a candle at 1900, a
/// bulb at 2700, noon at 5500, the white of sRGB near 6500 and a blue sky above 10 000. Between
/// 1000 and 40 000.
///
/// Planck's law over the eye's colour matching functions of CIE 1931, as Wyman, Sloan and
/// Shirley fit them (2013), then to sRGB. The renderer turns it back to linear light. Its
/// chromaticity is within 0.0015 of the Planckian locus from 2500 K up, and within 0.005 below.
#[must_use]
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)] // From 0..1 to 0..255.
pub fn temperature(kelvin: f32) -> [u8; 3] {
    let [x, y, z] = black_body(f64::from(kelvin));
    let rgb = [
        3.2406 * x - 1.5372 * y - 0.4986 * z,
        -0.9689 * x + 1.8758 * y + 0.0415 * z,
        0.0557 * x - 0.2040 * y + 1.0570 * z,
    ]
    .map(|c| c.max(0.0));
    let most = rgb.iter().copied().fold(f64::MIN_POSITIVE, f64::max);
    rgb.map(|c| ((c / most).powf(1.0 / 2.2) * 255.0).round() as u8)
}

/// X, Y and Z of a black body, in no particular unit.
fn black_body(kelvin: f64) -> [f64; 3] {
    // The second radiation constant, in metre kelvins.
    const C2: f64 = 1.438_776_877e-2;
    // Something that isn't a number is white.
    let kelvin = if kelvin.is_nan() {
        6504.0
    } else {
        kelvin.clamp(1000.0, 40_000.0)
    };
    let mut sum = [0.0; 3];
    for nm in 360..=830 {
        let nm = f64::from(nm);
        let metres = nm * 1e-9;
        let radiance = 1.0 / (metres.powi(5) * ((C2 / (metres * kelvin)).exp() - 1.0));
        for (s, m) in sum.iter_mut().zip(matching(nm)) {
            *s += radiance * m;
        }
    }
    sum
}

/// The colour matching functions of CIE 1931 at `nm`, as a sum of lobes that are Gaussian on each
/// side, after Wyman, Sloan and Shirley (2013), "Simple Analytic Approximations to the CIE XYZ
/// Color Matching Functions".
pub(crate) fn matching(nm: f64) -> [f64; 3] {
    let g = |mu: f64, below: f64, above: f64| {
        let t = (nm - mu) / if nm < mu { below } else { above };
        (-0.5 * t * t).exp()
    };
    [
        1.056 * g(599.8, 37.9, 31.0) + 0.362 * g(442.0, 16.0, 26.7) - 0.065 * g(501.1, 20.4, 26.2),
        0.821 * g(568.8, 46.9, 40.5) + 0.286 * g(530.9, 16.3, 31.1),
        1.217 * g(437.0, 11.8, 36.0) + 0.681 * g(459.0, 26.0, 13.8),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lamp(x: f32, strength: f32) -> Light {
        Light {
            at: Vec3::X * x,
            color: [255, 255, 255],
            strength,
            reach: 5.0,
            beam: Beam::Around,
            shadows: false,
            cookie: None,
        }
    }

    fn sun(toward: Vec3) -> Light {
        Light {
            beam: Beam::Parallel { toward },
            at: Vec3::new(f32::NAN, 0.0, 0.0),
            reach: 0.0,
            ..lamp(0.0, 1.0)
        }
    }

    #[test]
    fn a_frame_has_every_parallel_light_first_then_the_lamps_nearest_to_the_eye() {
        let mut lights: Vec<Light> = (0..12u8).map(|i| lamp(f32::from(i) - 1.5, 1.0)).collect();
        lights.push(lamp(0.0, 0.0));
        lights.push(lamp(0.0, f32::INFINITY));
        lights.push(Light {
            reach: 0.0,
            ..lamp(0.0, 1.0)
        });
        lights.push(Light {
            color: [0; 3],
            ..lamp(0.0, 1.0)
        });
        lights.push(lamp(f32::NAN, 1.0));
        // Parallel lights need no place and no reach, only a way.
        lights.push(sun(Vec3::new(0.0, -2.0, 0.0)));
        lights.push(sun(Vec3::new(f32::NAN, -1.0, 0.0)));
        lights.push(sun(Vec3::X));
        let (chosen, parallel) = lamps(&lights, Vec3::ZERO);
        assert_eq!(parallel, 2);
        assert_eq!(chosen[0].toward, [0.0, -1.0, 0.0]);
        assert_eq!(chosen[1].toward, [1.0, 0.0, 0.0]);
        let xs: Vec<f32> = chosen[2..].iter().map(|l| l.at[0]).collect();
        // At the same distance, the order given.
        assert_eq!(
            xs,
            [-0.5, 0.5, -1.5, 1.5, 2.5, 3.5, 4.5, 5.5, 6.5, 7.5, 8.5, 9.5]
        );
    }

    #[test]
    fn a_frame_keeps_at_most_lights_and_the_nearest() {
        #[allow(clippy::cast_precision_loss)] // Small numbers.
        let many: Vec<Light> = (0..LIGHTS + 10)
            .map(|i| lamp((LIGHTS + 10 - i) as f32, 1.0))
            .chain([sun(-Vec3::Y)])
            .collect();
        let (chosen, parallel) = lamps(&many, Vec3::ZERO);
        assert_eq!((chosen.len(), parallel), (LIGHTS, 1));
        assert_eq!(chosen[1].at[0], 1.0);
        #[allow(clippy::cast_precision_loss)] // Small numbers.
        let last = (LIGHTS - 1) as f32;
        assert_eq!(chosen[LIGHTS - 1].at[0], last);
    }

    #[test]
    fn a_lamp_is_linear_light_and_its_cone_is_full_inside_and_dark_outside() {
        let bulb = Lamp::new(&Light {
            color: [255, 0, 128],
            strength: 2.0,
            ..lamp(1.0, 1.0)
        });
        let pi = std::f32::consts::PI;
        assert_eq!(bulb.color[..2], [2.0 * pi, 0.0]);
        assert!((bulb.color[2] - 2.0 * pi * linear(128)).abs() < 1e-6);
        assert!((linear(128) - 0.2195).abs() < 1e-3, "{}", linear(128));
        // All around: the cone gives 1 everywhere, and culling sees no cone.
        assert_eq!((bulb.scale, bulb.offset), (0.0, 1.0));
        assert_eq!((bulb.cos_outer, bulb.sin_outer), (-1.0, 0.0));
        let spot = Lamp::new(&Light {
            beam: Beam::Cone {
                toward: Vec3::new(0.0, -2.0, 0.0),
                inner: 0.2,
                outer: 0.5,
            },
            ..lamp(1.0, 1.0)
        });
        assert_eq!(spot.toward, [0.0, -1.0, 0.0]);
        assert_eq!(
            (spot.cos_outer, spot.sin_outer),
            (0.5f32.cos(), 0.5f32.sin())
        );
        // At an angle from the middle of the cone.
        let cone = |angle: f64| spot.cone(turned(-Vec3::Y, angle));
        assert_eq!(cone(0.0), 1.0);
        assert!(cone(0.19) >= 1.0 - 1e-5);
        assert!(cone(0.35) > 0.1 && cone(0.35) < 0.9, "{}", cone(0.35));
        assert!(cone(0.51) <= 1e-5);
        // As glTF has it: linear in the cosine between those of the inner and outer angles.
        let gltf = (0.35f64.cos() - 0.5f64.cos()) / (0.2f64.cos() - 0.5f64.cos());
        assert!(
            (f64::from(cone(0.35)) - gltf).abs() < 1e-5,
            "{}",
            cone(0.35)
        );
        // An inner angle beyond the outer one, and no way: a hard edge, down.
        let odd = Lamp::new(&Light {
            beam: Beam::Cone {
                toward: Vec3::ZERO,
                inner: 1.0,
                outer: 0.5,
            },
            strength: -1.0,
            ..lamp(1.0, 1.0)
        });
        assert_eq!(odd.toward, [0.0, -1.0, 0.0]);
        assert_eq!(odd.color, [0.0; 3]);
        assert!(odd.scale.is_finite() && odd.offset.is_finite());
        // A parallel light lights as much as the sun of the same strength, down by default.
        let parallel = Lamp::new(&sun(Vec3::ZERO));
        assert_eq!(parallel.toward, [0.0, -1.0, 0.0]);
        assert_eq!(parallel.color, [pi; 3]);
    }

    /// `axis` turned by `angle`, in f64, then a unit vector in f32 as the shader makes it.
    fn turned(axis: Vec3, angle: f64) -> Vec3 {
        let a = [axis.x, axis.y, axis.z].map(f64::from);
        let length = a.iter().map(|c| c * c).sum::<f64>().sqrt();
        let a = a.map(|c| c / length);
        // Across the axis, from its smallest component.
        let least = (0..3)
            .min_by(|&i, &j| a[i].abs().total_cmp(&a[j].abs()))
            .unwrap();
        let mut e = [0.0; 3];
        e[least] = 1.0;
        let across = [
            a[1] * e[2] - a[2] * e[1],
            a[2] * e[0] - a[0] * e[2],
            a[0] * e[1] - a[1] * e[0],
        ];
        let length = across.iter().map(|c| c * c).sum::<f64>().sqrt();
        #[allow(clippy::cast_possible_truncation)]
        let way = |i: usize| (a[i] * angle.cos() + across[i] / length * angle.sin()) as f32;
        Vec3::new(way(0), way(1), way(2)).normalized().unwrap()
    }

    fn spot(toward: Vec3, inner: f32, outer: f32) -> Lamp {
        Lamp::new(&Light {
            beam: Beam::Cone {
                toward,
                inner,
                outer,
            },
            ..lamp(1.0, 1.0)
        })
    }

    #[test]
    fn a_narrow_cone_is_full_on_its_axis_and_one_of_no_width_has_a_hard_edge() {
        let narrow = spot(-Vec3::Y, 0.005, 0.01);
        let narrow = |angle: f64| narrow.cone(turned(-Vec3::Y, angle));
        assert_eq!(narrow(0.0), 1.0);
        assert!(narrow(0.004) > 0.99, "{}", narrow(0.004));
        assert!(narrow(0.0075) > 0.1 && narrow(0.0075) < 0.9);
        assert_eq!(narrow(0.011), 0.0);
        let hard = spot(-Vec3::Y, 0.1, 0.1);
        let hard = |angle: f64| hard.cone(turned(-Vec3::Y, angle));
        assert_eq!((hard(0.0), hard(0.09), hard(0.11)), (1.0, 1.0, 0.0));
    }

    /// The issue: along (1, 1, 0), the cosine on the axis of a cone is 0.99999994 in f32, and a
    /// narrow cone gave it no light. Chords keep their precision at any width and any way.
    #[test]
    fn a_cone_of_any_width_along_any_way_is_full_on_its_axis_and_dark_beyond() {
        let ways = [
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::new(-0.3, 0.7, -0.2),
            Vec3::new(0.577, -0.577, 0.577),
            -Vec3::Y,
        ];
        let widths = [
            1e-4,
            2e-4,
            3.5e-4,
            1e-3,
            1e-2,
            0.1,
            0.5,
            1.0,
            std::f64::consts::FRAC_PI_2,
        ];
        for way in ways {
            for outer in widths {
                for inner in [0.0, outer / 2.0, outer] {
                    #[allow(clippy::cast_possible_truncation)]
                    let l = spot(way, inner as f32, outer as f32);
                    let cone = |angle: f64| l.cone(turned(way, angle));
                    let at = format!("{way:?}, {inner} to {outer}");
                    // With no inner angle the cone falls from its axis on, and a unit vector
                    // in f32 lies up to 1e-7 off it.
                    let full = if inner > 0.0 { 1.0 } else { 1.0 - 1e-5 };
                    assert!(cone(0.0) >= full, "{at}: {}", cone(0.0));
                    assert!(cone(inner * 0.9) >= full, "{at}: {}", cone(inner * 0.9));
                    assert_eq!(cone(outer * 1.01), 0.0, "{at}");
                    if inner < outer {
                        let half = cone((inner + outer) / 2.0);
                        assert!(half > 0.2 && half < 0.8, "{at}: {half}");
                    }
                }
            }
        }
    }

    /// Below 0.00035 rad, the cosines of the inner and outer angles differ by less than the
    /// epsilon of f32, or not at all. Their chords don't.
    #[test]
    fn the_narrowest_cones_are_full_on_their_axis() {
        let narrowest = spot(-Vec3::Y, 0.0, 0.0001);
        let cone = |angle: f64| narrowest.cone(turned(-Vec3::Y, angle));
        assert_eq!((cone(0.0), cone(0.00005)), (1.0, 1.0 - 0.25));
        assert_eq!(cone(0.000_101), 0.0);
        // No width: full up to the chord of its angle, dark one step of f32 beyond it.
        let none = spot(-Vec3::Y, 0.0002, 0.0002);
        let edge = chord(0.0002);
        let past = f32::from_bits(edge.to_bits() + 1);
        let at = |chord: f32| (none.offset - chord * none.scale).clamp(0.0, 1.0);
        assert_eq!((at(0.0), at(edge), at(past)), (1.0, 1.0, 0.0));
        assert_eq!(none.cone(-Vec3::Y), 1.0);
        // An angle of nothing, and one that rounds to nothing: finite, and full on the axis.
        for outer in [0.0, 1e-30] {
            let none = spot(-Vec3::Y, outer, outer);
            assert!(none.scale.is_finite() && none.offset.is_finite());
            assert_eq!(none.cone(-Vec3::Y), 1.0);
        }
    }

    /// Where a black body lies on the chromaticity diagram, after Kim et al. (2002), a cubic
    /// spline of the Planckian locus that is fit to the tabulated functions, not to the lobes.
    fn planckian_locus(t: f64) -> [f64; 2] {
        let x = if t < 4000.0 {
            -0.266_123_9e9 / t.powi(3) - 0.234_358_9e6 / t.powi(2) + 0.877_695_6e3 / t + 0.179_910
        } else {
            -3.025_846_9e9 / t.powi(3) + 2.107_037_9e6 / t.powi(2) + 0.222_634_7e3 / t + 0.240_390
        };
        let y = if t < 2222.0 {
            -1.106_381_4 * x.powi(3) - 1.348_110_20 * x * x + 2.185_558_32 * x - 0.202_196_83
        } else if t < 4000.0 {
            -0.954_947_6 * x.powi(3) - 1.374_185_93 * x * x + 2.091_370_15 * x - 0.167_488_67
        } else {
            3.081_758_0 * x.powi(3) - 5.873_386_70 * x * x + 3.751_129_97 * x - 0.370_014_83
        };
        [x, y]
    }

    #[test]
    fn a_black_body_lies_on_the_planckian_locus() {
        for t in [
            1700.0, 2000.0, 2700.0, 3500.0, 4500.0, 5500.0, 6500.0, 9000.0, 15_000.0, 24_000.0,
        ] {
            let [x, y, z] = black_body(t);
            let sum = x + y + z;
            let [lx, ly] = planckian_locus(t);
            let error = (x / sum - lx).hypot(y / sum - ly);
            // The lobes miss most in deep red, where the eye sees least.
            let allowed = if t < 2500.0 { 5e-3 } else { 1.5e-3 };
            assert!(
                error < allowed,
                "{t} K: ({}, {}) against ({lx}, {ly})",
                x / sum,
                y / sum
            );
        }
    }

    #[test]
    fn warm_is_red_and_cool_is_blue_and_6500_kelvin_is_almost_white() {
        let white = temperature(6504.0);
        assert!(white.iter().all(|&c| c >= 245), "{white:?}");
        let candle = temperature(1900.0);
        assert_eq!(candle[0], 255);
        assert!(candle[2] < candle[1] && candle[1] < 180, "{candle:?}");
        let sky = temperature(15_000.0);
        assert_eq!(sky[2], 255);
        assert!(sky[0] < sky[1] && sky[1] < 255, "{sky:?}");
        // Warmer is redder, all along.
        let ratios: Vec<f32> = (10u16..=40)
            .map(|h| {
                let [r, _, b] = temperature(f32::from(h) * 500.0);
                f32::from(b) / f32::from(r).max(1.0)
            })
            .collect();
        assert!(ratios.windows(2).all(|w| w[0] <= w[1]), "{ratios:?}");
        // Outside the range, the ends.
        assert_eq!(temperature(10.0), temperature(1000.0));
        assert_eq!(temperature(f32::INFINITY), temperature(40_000.0));
    }
}
