//! Lights as the shader reads them, which of them a frame keeps, and the colour of a black body.

use crate::{Beam, Light};
use bytemuck::{Pod, Zeroable};
use kepler_math::Vec3;

/// The most [`Light`]s that a frame has. See [`Renderer::set_lights`](crate::Renderer::set_lights).
pub const LIGHTS: usize = 1024;

/// A [`Light`] for the shader. 64 bytes, as `Lamp` in `cluster.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct Lamp {
    pub at: [f32; 3],
    pub reach: f32,
    /// Linear, times the strength and π, as the sun is.
    pub color: [f32; 3],
    /// The cone: `dot(toward, -to_light) * scale + offset`, between 0 and 1, then squared, as
    /// glTF's KHR_lights_punctual has it. With 0 and 1 it lights all around.
    pub scale: f32,
    /// Where the light goes: the axis of a cone, or the way of a parallel light.
    pub toward: [f32; 3],
    pub offset: f32,
    /// Of the outer angle of a cone, for culling. A bulb has the cosine -1: all around.
    pub cos_outer: f32,
    pub sin_outer: f32,
    pub pad: [f32; 2],
}

impl Lamp {
    pub fn new(light: &Light) -> Self {
        let strength = light.strength.max(0.0) * std::f32::consts::PI;
        let color = light.color.map(|c| linear(c) * strength);
        let at = [light.at.x, light.at.y, light.at.z];
        let reach = light.reach.max(0.0);
        let (toward, scale, offset, cos_outer, sin_outer) = match light.beam {
            Beam::Around => (Vec3::Y, 0.0, 1.0, -1.0, 0.0),
            Beam::Parallel { toward } => {
                (toward.normalized().unwrap_or(-Vec3::Y), 0.0, 1.0, -1.0, 0.0)
            }
            Beam::Cone {
                toward,
                inner,
                outer,
            } => {
                let outer = outer.clamp(0.0, std::f32::consts::PI);
                let (sin_outer, cos_outer) = outer.sin_cos();
                let inner = inner.clamp(0.0, outer).cos();
                // Narrow cones keep their real width, however small: near 1 the cosines of a cone
                // under 0.00035 rad differ by one step of f32, less than its epsilon. Only a cone
                // of no width gets a hard edge, full from its outer cosine on.
                let width = inner - cos_outer;
                let (scale, offset) = if width > 0.0 {
                    let scale = 1.0 / width;
                    (scale, -cos_outer * scale)
                } else {
                    // 2^24: one step of f32 below 1 takes the cone from 1 to 0. A power of two
                    // keeps the outer cosine exact in the offset.
                    const HARD: f32 = 16_777_216.0;
                    (HARD, 1.0 - cos_outer * HARD)
                };
                (
                    toward.normalized().unwrap_or(-Vec3::Y),
                    scale,
                    offset,
                    cos_outer,
                    sin_outer,
                )
            }
        };
        Self {
            at,
            reach,
            color,
            scale,
            toward: [toward.x, toward.y, toward.z],
            offset,
            cos_outer,
            sin_outer,
            pad: [0.0; 2],
        }
    }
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
        // As the shader computes it, at an angle from the middle of the cone.
        let cone = |angle: f32| (angle.cos() * spot.scale + spot.offset).clamp(0.0, 1.0);
        assert_eq!(cone(0.0), 1.0);
        assert!(cone(0.19) >= 1.0 - 1e-5);
        assert!(cone(0.35) > 0.1 && cone(0.35) < 0.9, "{}", cone(0.35));
        assert!(cone(0.51) <= 1e-5);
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

    #[test]
    fn a_narrow_cone_is_full_on_its_axis_and_one_of_no_width_has_a_hard_edge() {
        let spot = |inner: f32, outer: f32| {
            let l = Lamp::new(&Light {
                beam: Beam::Cone {
                    toward: -Vec3::Y,
                    inner,
                    outer,
                },
                ..lamp(1.0, 1.0)
            });
            move |angle: f32| (angle.cos() * l.scale + l.offset).clamp(0.0, 1.0)
        };
        let narrow = spot(0.005, 0.01);
        assert_eq!(narrow(0.0), 1.0);
        assert!(narrow(0.004) > 0.99, "{}", narrow(0.004));
        assert!(narrow(0.0075) > 0.1 && narrow(0.0075) < 0.9);
        assert_eq!(narrow(0.011), 0.0);
        let hard = spot(0.1, 0.1);
        assert_eq!((hard(0.0), hard(0.09), hard(0.11)), (1.0, 1.0, 0.0));
    }

    /// Below 0.00035 rad, the cosines of the inner and outer angles differ by less than the
    /// epsilon of f32, or not at all.
    #[test]
    fn the_narrowest_cones_are_full_on_their_axis() {
        let spot = |inner: f32, outer: f32| {
            let l = Lamp::new(&Light {
                beam: Beam::Cone {
                    toward: -Vec3::Y,
                    inner,
                    outer,
                },
                ..lamp(1.0, 1.0)
            });
            move |cos: f32| {
                let cone = (cos * l.scale + l.offset).clamp(0.0, 1.0);
                cone * cone
            }
        };
        let below = 1.0 - f32::EPSILON / 2.0;
        // One step of f32 apart.
        assert_eq!(0.0003f32.cos(), below);
        let one_step = spot(0.0, 0.0003);
        assert_eq!((one_step(1.0), one_step(below)), (1.0, 0.0));
        // The same cosine: a hard edge, full on it.
        assert_eq!(0.0001f32.cos(), 1.0);
        let none = spot(0.0, 0.0001);
        assert_eq!((none(1.0), none(below)), (1.0, 0.0));
        let none = spot(0.0002, 0.0002);
        assert_eq!((none(1.0), none(below)), (1.0, 0.0));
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
