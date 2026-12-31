//! The bare DSP blocks of the [`Graph`](crate::Graph): gain, pan, a delay line, biquad filters, an
//! envelope and a limiter.
//!
//! The same samples come out natively and as wasm, bit for bit. Each block uses only `+ - * /` and
//! `sqrt` on `f32`, which IEEE 754 rounds the same everywhere, and takes `sin`, `exp` and `pow` from
//! `kepler-math`, not from the platform's math library.

use kepler_math::f32 as math;
use std::f32::consts::{FRAC_PI_4, TAU};

/// The factor of a gain in decibels: 0 dB is 1, -6 dB about a half.
#[must_use]
pub fn decibels(db: f32) -> f32 {
    math::pow(10.0, db / 20.0)
}

/// The gains of the left and the right channel for a place in the stereo field, from -1 (left) to 1
/// (right). A constant-power law: `left² + right²` is 1 everywhere, so a sound that moves across
/// stays as loud. The middle is -3 dB on each side.
#[must_use]
pub fn pan(position: f32) -> (f32, f32) {
    let angle = (math::clamp(position, -1.0, 1.0) + 1.0) * FRAC_PI_4;
    let (sin, cos) = math::sin_cos(angle);
    // At the right edge the cosine of the rounded quarter turn is a hair below 0.
    (math::max(cos, 0.0), sin)
}

/// A delay line of a fixed length, with feedback: an echo. It gives only the delayed sound.
#[derive(Clone, Debug)]
pub struct Delay {
    line: Vec<f32>,
    at: usize,
    feedback: f32,
}

impl Delay {
    /// Delays by `samples`, at least 1. Each echo is `feedback` times the one before; keep it below 1.
    #[must_use]
    pub fn new(samples: usize, feedback: f32) -> Self {
        Self {
            line: vec![0.0; samples.max(1)],
            at: 0,
            feedback,
        }
    }

    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.line[self.at];
        self.line[self.at] = x + self.feedback * y;
        self.at = (self.at + 1) % self.line.len();
        y
    }
}

/// What a [`Biquad`] lets through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// Below the frequency. With `q` 1/√2 it is a Butterworth filter: -3 dB at the frequency.
    LowPass,
    /// Above the frequency.
    HighPass,
    /// Around the frequency, 0 dB at its peak. A higher `q` makes the band narrower.
    BandPass,
    /// Lifts or lowers what is below the frequency by these decibels, and half as much at it.
    LowShelf(f32),
    /// Lifts or lowers what is above the frequency by these decibels, and half as much at it.
    HighShelf(f32),
}

/// A biquad filter, after Robert Bristow-Johnson's Audio EQ Cookbook. One channel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Biquad {
    b: [f32; 3],
    a: [f32; 2],
    z: [f32; 2],
}

impl Biquad {
    /// A filter at `frequency` Hz, for samples at `rate` Hz. `q` is the quality: 1/√2 for a flat one.
    ///
    /// # Panics
    /// If `frequency` is not above 0 and below half of `rate`, if `q` is not finite and above 0,
    /// if a shelf's gain is not finite, or if the settings overflow the coefficients, such as a q
    /// too close to 0 or a shelf too steep. Such a filter would give infinity and then NaN. Also if
    /// the rounded coefficients put a pole on or outside the unit circle, which happens within a
    /// few hertz of 0 or of half of `rate`: the output would grow, or ring forever.
    #[must_use]
    pub fn new(shape: Shape, frequency: f32, q: f32, rate: u32) -> Self {
        let nyquist = rate as f32 / 2.0;
        assert!(
            frequency > 0.0 && frequency < nyquist,
            "a filter at {frequency} Hz needs 0 < frequency < {nyquist} Hz"
        );
        assert!(
            q.is_finite() && q > 0.0,
            "a filter needs a finite q above 0, not {q}"
        );
        if let Shape::LowShelf(db) | Shape::HighShelf(db) = shape {
            assert!(db.is_finite(), "a shelf needs a finite gain, not {db} dB");
        }
        let w = TAU * frequency / rate as f32;
        let (sin, cos) = math::sin_cos(w);
        let alpha = sin / (2.0 * q);
        let ([b0, b1, b2], [a0, a1, a2]) = match shape {
            Shape::LowPass => (
                [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::HighPass => (
                [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0],
                [1.0 + alpha, -2.0 * cos, 1.0 - alpha],
            ),
            Shape::BandPass => ([alpha, 0.0, -alpha], [1.0 + alpha, -2.0 * cos, 1.0 - alpha]),
            Shape::LowShelf(db) => {
                let a = math::pow(10.0, db / 40.0);
                let s = 2.0 * math::sqrt(a) * alpha;
                (
                    [
                        a * ((a + 1.0) - (a - 1.0) * cos + s),
                        2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                        a * ((a + 1.0) - (a - 1.0) * cos - s),
                    ],
                    [
                        (a + 1.0) + (a - 1.0) * cos + s,
                        -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                        (a + 1.0) + (a - 1.0) * cos - s,
                    ],
                )
            }
            Shape::HighShelf(db) => {
                let a = math::pow(10.0, db / 40.0);
                let s = 2.0 * math::sqrt(a) * alpha;
                (
                    [
                        a * ((a + 1.0) + (a - 1.0) * cos + s),
                        -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                        a * ((a + 1.0) + (a - 1.0) * cos - s),
                    ],
                    [
                        (a + 1.0) - (a - 1.0) * cos + s,
                        2.0 * ((a - 1.0) - (a + 1.0) * cos),
                        (a + 1.0) - (a - 1.0) * cos - s,
                    ],
                )
            }
        };
        let b = [b0 / a0, b1 / a0, b2 / a0];
        let a = [a1 / a0, a2 / a0];
        // Finite settings can still overflow: a tiny q makes alpha infinite, a huge shelf gain `a`.
        assert!(
            b.iter().chain(&a).all(|c| c.is_finite()),
            "a filter at {frequency} Hz with q {q} and {shape:?} overflows: coefficients {b:?} {a:?}"
        );
        // Rounding moves the poles. Near 0 Hz the cosine rounds to 1 and they can leave the unit
        // circle, so the output grows until it is infinite. The poles of z² + a1·z + a2 lie inside
        // it when a2 < 1 and 1 ± a1 + a2 > 0. In f64 these sums of f32 values are exact.
        let [a1, a2] = a.map(f64::from);
        assert!(
            a2 < 1.0 && 1.0 + a1 + a2 > 0.0 && 1.0 - a1 + a2 > 0.0,
            "a filter at {frequency} Hz with q {q} and {shape:?} is unstable in f32: coefficients {b:?} {a:?}"
        );
        Self { b, a, z: [0.0; 2] }
    }

    /// Transposed direct form II.
    pub fn process(&mut self, x: f32) -> f32 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// An attack, decay, sustain and release, each straight. Times in samples.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Envelope {
    /// From 0 to 1.
    pub attack: u64,
    /// From 1 to `sustain`.
    pub decay: u64,
    /// The level while the sound is held.
    pub sustain: f32,
    /// From where it was to 0, after the sound lets go.
    pub release: u64,
}

impl Envelope {
    /// The level `age` samples after the start, while the sound is held.
    #[must_use]
    pub fn held(&self, age: u64) -> f32 {
        if age < self.attack {
            return age as f32 / self.attack as f32;
        }
        let into = age - self.attack;
        if into < self.decay {
            return 1.0 + (self.sustain - 1.0) * (into as f32 / self.decay as f32);
        }
        self.sustain
    }

    /// The level `since` samples after the sound let go, which it held for `held` samples. `None`
    /// once the release is over.
    #[must_use]
    pub fn released(&self, held: u64, since: u64) -> Option<f32> {
        (since < self.release).then(|| self.held(held) * (1.0 - since as f32 / self.release as f32))
    }
}

/// A peak limiter on a pair of channels. It lowers the gain at once when a sample would go past the
/// ceiling, so none does, and gives it back over the release.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limiter {
    ceiling: f32,
    /// How much of the way back to 1 the gain goes in a sample.
    back: f32,
    gain: f32,
}

impl Limiter {
    /// `release` is in samples: in that time the gain goes about two thirds of the way back to 1.
    #[must_use]
    pub fn new(ceiling: f32, release: u64) -> Self {
        Self {
            ceiling,
            back: 1.0 - math::exp(-1.0 / release.max(1) as f32),
            gain: 1.0,
        }
    }

    /// Both channels get the same gain, so the sound stays where it was in the stereo field.
    pub fn process(&mut self, [left, right]: [f32; 2]) -> [f32; 2] {
        let peak = math::max(left.abs(), right.abs());
        if peak * self.gain > self.ceiling {
            self.gain = self.ceiling / peak;
        }
        let out = [left * self.gain, right * self.gain];
        self.gain += (1.0 - self.gain) * self.back;
        out
    }
}
