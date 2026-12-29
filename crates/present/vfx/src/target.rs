//! Targets: what an effect promises in numbers, as animation markers do for a clip. A seeded run
//! measures them, and each miss names the target, the number and a field to change.

use crate::doc::{Fields, hex, to_srgb};
use crate::{Error, Report};
use kepler_math::{Vec3, f32 as m};

/// A number of a [`Report`] that a target can bound.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Measure {
    Duration,
    PeakAlive,
    Height,
    Spread,
    Coverage,
}

impl Measure {
    const ALL: [Self; 5] = [
        Self::Duration,
        Self::PeakAlive,
        Self::Height,
        Self::Spread,
        Self::Coverage,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Duration => "duration",
            Self::PeakAlive => "peak_alive",
            Self::Height => "height",
            Self::Spread => "spread",
            Self::Coverage => "coverage",
        }
    }

    #[allow(clippy::cast_precision_loss)] // A count of particles.
    fn of(self, report: &Report) -> f32 {
        match self {
            Self::Duration => report.duration,
            Self::PeakAlive => report.peak_alive as f32,
            Self::Height => report.height,
            Self::Spread => report.spread,
            Self::Coverage => report.coverage,
        }
    }

    /// What to change when the number is too low, and when it is too high.
    fn fixes(self) -> [&'static str; 2] {
        match self {
            Self::Duration => [
                "raise `init.life`, or `spawn.duration`",
                "lower `init.life`, or `spawn.duration`",
            ],
            Self::PeakAlive => [
                "raise `spawn.rate` or the counts of `spawn.bursts`, or `init.life`",
                "lower `spawn.rate` or the counts of `spawn.bursts`, or `init.life`",
            ],
            Self::Height => [
                "raise the speed of `init.velocity`, or lower a `gravity` or `drag` of `update`",
                "lower the speed of `init.velocity`, or raise a `gravity` or `drag` of `update`",
            ],
            Self::Spread => [
                "widen the `angle` of `init.velocity`, or the shape of `init.position`",
                "narrow the `angle` of `init.velocity`, or the shape of `init.position`",
            ],
            Self::Coverage => [
                "raise `render.size` or the number of particles",
                "lower `render.size` or the number of particles",
            ],
        }
    }
}

/// What an effect promises.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// The measure is from `low` to `high`.
    Range {
        measure: Measure,
        low: f32,
        high: f32,
    },
    /// The mean colour at the start, or at the end, is within `within` of this sRGB colour in
    /// each channel, from 0 to 1.
    Color {
        end: bool,
        srgb: [f32; 3],
        within: f32,
    },
    /// Particles move on average within `within` degrees of `way`.
    Direction { way: Vec3, within: f32 },
}

/// A target that the run missed.
#[derive(Clone, Debug, PartialEq)]
pub struct Miss {
    /// Such as `targets.height`.
    pub target: String,
    pub measured: String,
    pub wanted: String,
    pub fix: String,
}

impl std::fmt::Display for Miss {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}`: measured {}, wanted {}. Fix: {}",
            self.target, self.measured, self.wanted, self.fix
        )
    }
}

pub(crate) fn parse(t: &mut Fields) -> Result<Vec<Target>, Error> {
    let mut targets = vec![];
    for measure in Measure::ALL {
        let name = measure.name();
        if let Some([low, high]) = range(t, name)? {
            targets.push(Target::Range { measure, low, high });
        }
    }
    for (key, end) in [("color_from", false), ("color_to", true)] {
        let mut c = t.table(key)?;
        if c.has_any() {
            let linear = c.color("color", [f32::NAN; 4])?;
            if linear[0].is_nan() {
                return Err(Error::new(
                    &c.path("color"),
                    "it is missing",
                    "give a colour such as \"#ff8030\"",
                ));
            }
            let within = c.number("within", Some(0.15))?;
            c.finish()?;
            targets.push(Target::Color {
                end,
                srgb: [0, 1, 2].map(|i| to_srgb(linear[i])),
                within,
            });
        }
    }
    let mut d = t.table("direction")?;
    if d.has_any() {
        let way = d.vec3("way", None)?;
        let way = way.normalized().ok_or_else(|| {
            Error::new(
                &d.path("way"),
                "the way has no length",
                "give the way particles move, such as [0, 1, 0]",
            )
        })?;
        let within = d.number("within", Some(30.0))?;
        d.finish()?;
        targets.push(Target::Direction { way, within });
    }
    t.finish()?;
    Ok(targets)
}

fn range<'a>(t: &mut Fields<'a>, key: &'a str) -> Result<Option<[f32; 2]>, Error> {
    let Some([low, high]) = t.pair(key)? else {
        return Ok(None);
    };
    if low > high {
        return Err(Error::new(
            &t.path(key),
            format!("the range [{low}, {high}] is empty"),
            "give the lowest number first",
        ));
    }
    Ok(Some([low, high]))
}

impl Target {
    /// Whether `report` meets it, and if not, what to change.
    #[must_use]
    pub fn check(&self, report: &Report) -> Option<Miss> {
        match *self {
            Self::Range { measure, low, high } => {
                let x = measure.of(report);
                if (low..=high).contains(&x) {
                    return None;
                }
                let [up, down] = measure.fixes();
                Some(Miss {
                    target: format!("targets.{}", measure.name()),
                    measured: format!("{x}"),
                    wanted: format!("from {low} to {high}"),
                    fix: (if x < low { up } else { down }).to_owned(),
                })
            }
            Self::Color { end, srgb, within } => {
                let measured = if end {
                    report.color_to
                } else {
                    report.color_from
                };
                let off = (0..3).fold(0.0, |a, i| m::max(a, (measured[i] - srgb[i]).abs()));
                if off <= within {
                    return None;
                }
                let (key, keys) = if end {
                    ("color_to", "the last keys")
                } else {
                    ("color_from", "the first keys")
                };
                Some(Miss {
                    target: format!("targets.{key}"),
                    measured: hex(measured),
                    wanted: format!("{} within {within}", hex(srgb)),
                    fix: format!(
                        "change {keys} of `render.color`, or `init.color`, towards {}",
                        hex(srgb)
                    ),
                })
            }
            Self::Direction { way, within } => {
                let d = report.direction;
                let angle = m::acos(m::clamp(d.dot(way), -1.0, 1.0)).to_degrees();
                if d.length() > 0.0 && angle <= within {
                    return None;
                }
                Some(Miss {
                    target: "targets.direction".to_owned(),
                    measured: format!("[{:.2}, {:.2}, {:.2}]", d.x, d.y, d.z),
                    wanted: format!(
                        "within {within} degrees of [{:.2}, {:.2}, {:.2}]",
                        way.x, way.y, way.z
                    ),
                    fix: "turn the `axis` of `init.velocity`, or change the forces of `update`"
                        .to_owned(),
                })
            }
        }
    }
}

/// Each target that `report` misses.
#[must_use]
pub fn check(targets: &[Target], report: &Report) -> Vec<Miss> {
    targets.iter().filter_map(|t| t.check(report)).collect()
}
