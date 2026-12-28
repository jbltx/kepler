//! The placeholders, made in code. Mono, at [`RATE`].

use crate::Placeholder;
use std::f32::consts::TAU;

/// Samples per second.
pub const RATE: u32 = 44_100;

/// The samples of a placeholder, from -1 to 1. The same each time.
#[must_use]
pub fn synthesize(placeholder: Placeholder) -> Vec<f32> {
    match placeholder {
        Placeholder::Burst => burst(),
        Placeholder::Rumble => rumble(),
        Placeholder::Thud => thud(),
    }
}

fn samples(seconds: f32) -> usize {
    (seconds * RATE as f32) as usize
}

/// White noise from xorshift32. A fixed seed, so a test hears the same.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }
}

fn burst() -> Vec<f32> {
    let mut noise = Noise(0x9e37_79b9);
    let mut low = 0.0;
    (0..samples(0.4))
        .map(|i| {
            let t = i as f32 / RATE as f32;
            // Bright at first, then darker as it dies away.
            let cut = 0.6 * (-t * 6.0).exp() + 0.05;
            low += cut * (noise.next() - low);
            let attack = (t / 0.004).min(1.0);
            low * attack * (-t * 9.0).exp()
        })
        .collect()
}

fn rumble() -> Vec<f32> {
    const SECONDS: f32 = 2.0;
    const FADE: f32 = 0.25;
    let (n, fade) = (samples(SECONDS), samples(FADE));
    let mut noise = Noise(0x2545_f491);
    let mut low = 0.0;
    let raw: Vec<f32> = (0..n + fade)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            low += 0.004 * (noise.next() - low);
            // Whole cycles in two seconds, so the tones meet themselves at the seam.
            let swell = 0.75 + 0.25 * (TAU * 0.5 * t).sin();
            let tones = 0.35 * (TAU * 41.0 * t).sin() + 0.2 * (TAU * 55.5 * t).sin();
            (low * 6.0 + tones) * swell * 0.8
        })
        .collect();
    // The start fades in from what follows the end, so the last sample leads into the first.
    let mut out = raw[..n].to_vec();
    for (i, sample) in out.iter_mut().take(fade).enumerate() {
        let w = i as f32 / fade as f32;
        *sample = *sample * w + raw[n + i] * (1.0 - w);
    }
    out
}

fn thud() -> Vec<f32> {
    let mut noise = Noise(0x6a09_e667);
    let mut phase = 0.0;
    (0..samples(0.18))
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let pitch = 60.0 + 110.0 * (-t * 30.0).exp();
            phase += TAU * pitch / RATE as f32;
            let envelope = (t / 0.002).min(1.0) * (-t * 22.0).exp();
            (0.8 * phase.sin() + 0.2 * noise.next()) * envelope
        })
        .collect()
}
