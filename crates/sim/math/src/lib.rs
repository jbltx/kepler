//! Numbers for the simulation: the same bits on every platform.
//!
//! `std` sends `sin`, `powf` and the like to the platform's math library, and those libraries round
//! differently. This crate uses the pure Rust `libm` instead. It is the only place the simulation
//! may take such functions from. `+ - * /`, `sqrt`, `floor`, `ceil`, `trunc` and `abs` are exact in
//! IEEE 754, so `std` is fine for those.

mod random;
mod vector;

pub use random::{InvalidRange, Pcg32};
pub use vector::{Quat, Transform, Vec3};

macro_rules! functions {
    ($name:ident, $float:ty, $doc:literal, $($f:ident => $lib:ident ( $($arg:ident),+ )),+ $(,)?) => {
        #[doc = $doc]
        pub mod $name {
            $(
                #[inline]
                #[must_use]
                pub fn $f($($arg: $float),+) -> $float {
                    libm::$lib($($arg),+)
                }
            )+

            /// The smaller value. If the two compare equal or one is NaN, this is `b`.
            /// `std` leaves the sign of `min(0.0, -0.0)` open, so it can differ by platform.
            #[inline]
            #[must_use]
            pub fn min(a: $float, b: $float) -> $float {
                if a < b { a } else { b }
            }

            /// The larger value. If the two compare equal or one is NaN, this is `b`.
            #[inline]
            #[must_use]
            pub fn max(a: $float, b: $float) -> $float {
                if a > b { a } else { b }
            }

            /// `low` wins when the bounds cross. NaN stays NaN.
            #[inline]
            #[must_use]
            pub fn clamp(value: $float, low: $float, high: $float) -> $float {
                if value < low {
                    low
                } else if value > high {
                    if high < low { low } else { high }
                } else {
                    value
                }
            }

            #[inline]
            #[must_use]
            pub fn sin_cos(x: $float) -> ($float, $float) {
                (sin(x), cos(x))
            }
        }
    };
}

functions!(f32, f32, "Functions on `f32`, for physics and transforms.",
    sin => sinf(x), cos => cosf(x), tan => tanf(x),
    asin => asinf(x), acos => acosf(x), atan => atanf(x), atan2 => atan2f(y, x),
    exp => expf(x), exp2 => exp2f(x), ln => logf(x), log2 => log2f(x), log10 => log10f(x),
    pow => powf(x, y), cbrt => cbrtf(x), hypot => hypotf(x, y), tanh => tanhf(x),
    rem => fmodf(x, y), round => roundf(x),
);

functions!(f64, f64, "Functions on `f64`, for UGAS values.",
    sin => sin(x), cos => cos(x), tan => tan(x),
    asin => asin(x), acos => acos(x), atan => atan(x), atan2 => atan2(y, x),
    exp => exp(x), exp2 => exp2(x), ln => log(x), log2 => log2(x), log10 => log10(x),
    pow => pow(x, y), cbrt => cbrt(x), hypot => hypot(x, y), tanh => tanh(x),
    rem => fmod(x, y), round => round(x),
);

/// A hash over the results of every function here, for comparing platforms.
#[doc(hidden)]
#[must_use]
pub fn digest() -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut add = |bits: u64| h = (h ^ bits).wrapping_mul(0x100_0000_01b3).rotate_left(29);
    let mut random = Pcg32::new(7, 0);
    for _ in 0..2000 {
        let (a, b) = (f64::from(random.next_f32()), f64::from(random.next_f32()));
        let (x, y) = ((a - 0.5) * 40.0, (b - 0.5) * 6.0);
        for v in [
            f64::sin(x),
            f64::cos(x),
            f64::tan(x),
            f64::asin(a),
            f64::acos(a),
            f64::atan(x),
            f64::atan2(y, x),
            f64::exp(y),
            f64::exp2(y),
            f64::ln(a + 0.1),
            f64::log2(a + 0.1),
            f64::log10(a + 0.1),
            f64::pow(a + 0.1, y),
            f64::cbrt(x),
            f64::hypot(x, y),
            f64::tanh(y),
            f64::rem(x, b + 0.1),
            f64::round(x),
            f64::max(x.sqrt(), 0.0),
        ] {
            add(v.to_bits());
        }
        #[allow(clippy::cast_possible_truncation)]
        let (a, b, x, y) = (
            a as core::primitive::f32,
            b as core::primitive::f32,
            x as core::primitive::f32,
            y as core::primitive::f32,
        );
        for v in [
            f32::sin(x),
            f32::cos(x),
            f32::tan(x),
            f32::asin(a),
            f32::acos(a),
            f32::atan(x),
            f32::atan2(y, x),
            f32::exp(y),
            f32::exp2(y),
            f32::ln(a + 0.1),
            f32::log2(a + 0.1),
            f32::log10(a + 0.1),
            f32::pow(a + 0.1, y),
            f32::cbrt(x),
            f32::hypot(x, y),
            f32::tanh(y),
            f32::rem(x, b + 0.1),
            f32::round(x),
        ] {
            add(v.to_bits().into());
        }
        let q = Quat::from_axis_angle(Vec3::new(a, b, 1.0), x);
        let v = q.rotate(Vec3::new(x, y, a));
        for v in [q.x, q.y, q.z, q.w, v.x, v.y, v.z] {
            add(v.to_bits().into());
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::{f32 as m32, f64 as m64};

    #[test]
    fn min_and_max_have_one_answer_for_signed_zero() {
        assert_eq!(m64::min(0.0, -0.0).to_bits(), (-0.0f64).to_bits());
        assert_eq!(m64::min(-0.0, 0.0).to_bits(), 0.0f64.to_bits());
        assert_eq!(m32::max(0.0, -0.0).to_bits(), (-0.0f32).to_bits());
    }

    #[test]
    fn clamp_prefers_the_low_bound() {
        assert_eq!(m64::clamp(5.0, 0.0, 3.0), 3.0);
        assert_eq!(m64::clamp(-1.0, 0.0, 3.0), 0.0);
        assert_eq!(m64::clamp(2.0, 4.0, 1.0), 4.0);
        assert_eq!(m64::clamp(5.0, 4.0, 1.0), 4.0);
        assert!(m64::clamp(f64::NAN, 0.0, 1.0).is_nan());
    }

    /// One hash over many inputs and every function. The same number must come out on x64, arm64
    /// and wasm32: `cargo xtask hash-compare` runs `digest` there too.
    #[test]
    fn functions_give_the_golden_bits() {
        assert_eq!(super::digest(), 0x0951_3aee_1100_64b0);
    }
}

/// Probe: a map without a fixed order.
#[must_use]
pub fn probe(values: &[u32]) -> Vec<u32> {
    let seen: std::collections::HashMap<u32, ()> = values.iter().map(|v| (*v, ())).collect();
    seen.into_keys().collect()
}
