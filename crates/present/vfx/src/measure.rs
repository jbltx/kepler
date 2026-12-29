//! The numbers of a seeded headless run, which the targets of an effect check and a one-line
//! summary puts in words.

use crate::doc::{hex, to_srgb};
use crate::expr::Inputs;
use crate::sim::{Particle, Run};
use crate::{Effect, Error};
use kepler_math::{Vec3, f32 as m};

/// A run ends after this many seconds even if particles still live.
pub const LONGEST: f32 = 20.0;
/// The measures of the screen come from a picture this many pixels across, every
/// [`SAMPLE_STEPS`] steps.
pub const PIXELS: usize = 64;
pub const SAMPLE_STEPS: u32 = 6;

/// What a run of an effect did.
#[derive(Clone, Debug, PartialEq)]
pub struct Report {
    /// Seconds until the last particle died, or [`LONGEST`] if they still live.
    pub duration: f32,
    /// Whether all particles died before [`LONGEST`].
    pub ended: bool,
    /// The most that lived at once.
    pub peak_alive: u32,
    /// Those alive every [`SAMPLE_STEPS`] steps, from the first step.
    pub alive: Vec<u32>,
    /// The box around every place a particle was.
    pub bounds: [Vec3; 2],
    /// The most that a particle rose above where the effect starts, in metres.
    pub height: f32,
    /// The farthest a particle went from where it starts, across, in metres.
    pub spread: f32,
    /// The mean sRGB colour of the first and last fifth of its time, weighted by alpha.
    pub color_from: [f32; 3],
    pub color_to: [f32; 3],
    /// The mean way that particles move, of length one, or zero if they stand still.
    pub direction: Vec3,
    /// The largest part of the picture of [`Effect::view`] that particles cover.
    pub coverage: f32,
    /// Particles that didn't fit into the capacity.
    pub dropped: u32,
}

/// Runs `effect` from its seed until nothing lives, and measures it.
///
/// # Errors
/// If an expression gives a number that isn't finite, naming it.
#[allow(clippy::cast_precision_loss)] // Counts of particles.
pub fn measure(effect: &Effect) -> Result<Report, Error> {
    let mut run = Run::new(effect);
    let origin = effect.init.position.origin();
    let mut report = Report {
        duration: 0.0,
        ended: false,
        peak_alive: 0,
        alive: vec![],
        bounds: [
            Vec3::new(f32::MAX, f32::MAX, f32::MAX),
            Vec3::new(f32::MIN, f32::MIN, f32::MIN),
        ],
        height: 0.0,
        spread: 0.0,
        color_from: [0.0; 3],
        color_to: [0.0; 3],
        direction: Vec3::ZERO,
        coverage: 0.0,
        dropped: 0,
    };
    // Each step's colour, summed with its weight.
    let mut colors: Vec<([f32; 3], f32)> = vec![];
    let mut motion = Vec3::ZERO;
    let mut steps = 0;
    loop {
        run.step()?;
        steps += 1;
        let mut count = 0;
        let mut color = ([0.0; 3], 0.0);
        for p in run.alive() {
            count += 1;
            let at = p.position();
            let [low, high] = &mut report.bounds;
            *low = Vec3::new(
                m::min(low.x, at.x),
                m::min(low.y, at.y),
                m::min(low.z, at.z),
            );
            *high = Vec3::new(
                m::max(high.x, at.x),
                m::max(high.y, at.y),
                m::max(high.z, at.z),
            );
            report.height = m::max(report.height, at.y - origin.y);
            let across = Vec3::new(at.x - origin.x, 0.0, at.z - origin.z).length();
            report.spread = m::max(report.spread, across);
            motion += p.velocity();
            let c = shade(effect, p);
            for (sum, x) in color.0.iter_mut().zip(c) {
                *sum += x * c[3];
            }
            color.1 += c[3];
        }
        colors.push(color);
        report.peak_alive = report.peak_alive.max(count);
        if (steps - 1) % SAMPLE_STEPS == 0 {
            report.alive.push(count);
            report.coverage = m::max(report.coverage, coverage(effect, run.alive()));
        }
        if run.is_over() {
            report.ended = true;
            break;
        }
        if run.time() >= LONGEST {
            break;
        }
    }
    report.duration = run.time();
    report.dropped = run.dropped();
    if report.peak_alive == 0 {
        report.bounds = [origin; 2];
    }
    report.direction = motion.normalized().unwrap_or(Vec3::ZERO);
    let fifth = (colors.len() / 5).max(1);
    report.color_from = mean(&colors[..fifth]);
    report.color_to = mean(&colors[colors.len() - fifth..]);
    Ok(report)
}

/// Its colour in the picture now: its own times the gradient's.
fn shade(effect: &Effect, p: &Particle) -> [f32; 4] {
    let ratio = Inputs {
        age: p.age,
        life: p.life,
        ..Inputs::default()
    }
    .ratio();
    let g = effect.render.gradient(ratio);
    std::array::from_fn(|i| p.color[i] * g[i])
}

fn mean(colors: &[([f32; 3], f32)]) -> [f32; 3] {
    let (mut sum, mut weight) = ([0.0; 3], 0.0);
    for (c, w) in colors {
        for i in 0..3 {
            sum[i] += c[i];
        }
        weight += w;
    }
    if weight <= 0.0 {
        return [0.0; 3];
    }
    sum.map(|c| to_srgb(c / weight))
}

/// The part of a square picture of the effect's view that these particles cover, as the
/// billboards draw them: a disc as wide as each one's size.
#[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)] // Pixels.
#[allow(clippy::cast_sign_loss)] // Clamped to at least 0.
fn coverage<'a>(effect: &Effect, alive: impl Iterator<Item = &'a Particle>) -> f32 {
    let matrix = effect.view.matrix(1.0);
    let mut covered = vec![false; PIXELS * PIXELS];
    let n = PIXELS as f32;
    for p in alive {
        if shade(effect, p)[3] < 1.0 / 255.0 {
            continue;
        }
        let at = p.position();
        let clip: [f32; 4] = std::array::from_fn(|row| {
            matrix[0][row] * at.x + matrix[1][row] * at.y + matrix[2][row] * at.z + matrix[3][row]
        });
        let w = clip[3];
        if w <= 1e-3 {
            continue;
        }
        let inputs = Inputs {
            age: p.age,
            life: p.life,
            time: 0.0,
            size: p.size,
            speed: p.velocity().length(),
        };
        let size = effect.render.size.eval(&inputs, &mut |_| 0.0);
        // In pixels: the picture is 2 wide in clip space.
        let radius = size * 0.5 * matrix[1][1] / w * n * 0.5;
        let x = (clip[0] / w * 0.5 + 0.5) * n;
        let y = (0.5 - clip[1] / w * 0.5) * n;
        let lo = |c: f32| m::clamp(m::floor(c - radius), 0.0, n) as usize;
        let hi = |c: f32| m::clamp(m::ceil(c + radius), 0.0, n) as usize;
        for py in lo(y)..hi(y) {
            for px in lo(x)..hi(x) {
                let (dx, dy) = (px as f32 + 0.5 - x, py as f32 + 0.5 - y);
                if dx * dx + dy * dy < radius * radius {
                    covered[py * PIXELS + px] = true;
                }
            }
        }
    }
    covered.iter().filter(|c| **c).count() as f32 / (n * n)
}

impl Report {
    /// One line that says what the run did, to compare with what was asked for, such as "300
    /// particles, white to red, rising 1.2 m, 0.8 m across, gone by 1.3 s".
    #[must_use]
    pub fn summary(&self) -> String {
        if self.peak_alive == 0 {
            return "nothing: no particle lived".to_owned();
        }
        let d = self.direction;
        let motion = if d.y > 0.5 {
            "rising"
        } else if d.y < -0.5 {
            "falling"
        } else if d.length() > 0.0 {
            "drifting"
        } else {
            "standing"
        };
        let end = if self.ended {
            format!("gone by {:.1} s", self.duration)
        } else {
            format!("still alive at {:.0} s", self.duration)
        };
        let from = name(self.color_from);
        let to = name(self.color_to);
        let color = if from == to {
            from.to_owned()
        } else {
            format!("{from} to {to}")
        };
        format!(
            "{} particles, {color}, {motion} {:.1} m, {:.1} m across, {end}",
            self.peak_alive,
            self.height,
            self.spread * 2.0
        )
    }

    /// The colours as `#rrggbb`.
    #[must_use]
    pub fn colors(&self) -> [String; 2] {
        [hex(self.color_from), hex(self.color_to)]
    }
}

/// A word for an sRGB colour.
fn name([r, g, b]: [f32; 3]) -> &'static str {
    let high = m::max(r, m::max(g, b));
    let low = m::min(r, m::min(g, b));
    if high < 0.15 {
        return "black";
    }
    if high - low < 0.15 * high {
        return if high > 0.8 { "white" } else { "grey" };
    }
    let delta = high - low;
    let hue = if high == r {
        60.0 * (((g - b) / delta) % 6.0)
    } else if high == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let hue = if hue < 0.0 { hue + 360.0 } else { hue };
    match hue {
        h if h < 15.0 => "red",
        h if h < 45.0 => "orange",
        h if h < 70.0 => "yellow",
        h if h < 160.0 => "green",
        h if h < 200.0 => "cyan",
        h if h < 260.0 => "blue",
        h if h < 300.0 => "purple",
        h if h < 340.0 => "pink",
        _ => "red",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_have_names() {
        let cases = [
            ([0.0, 0.0, 0.05], "black"),
            ([1.0, 1.0, 0.95], "white"),
            ([0.5, 0.5, 0.5], "grey"),
            ([1.0, 0.05, 0.0], "red"),
            ([1.0, 0.5, 0.1], "orange"),
            ([1.0, 0.9, 0.1], "yellow"),
            ([0.1, 0.9, 0.2], "green"),
            ([0.1, 0.9, 0.9], "cyan"),
            ([0.1, 0.3, 0.9], "blue"),
            ([0.6, 0.1, 0.9], "purple"),
            ([0.9, 0.1, 0.6], "pink"),
            ([0.9, 0.0, 0.1], "red"),
        ];
        for (c, n) in cases {
            assert_eq!(name(c), n, "{c:?}");
        }
    }
}
