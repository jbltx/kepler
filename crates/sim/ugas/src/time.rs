use kepler_math::f64::round;
use serde::{Deserialize, Serialize};

const UNITS_PER_SECOND: f64 = 6e9;
const UNITS_PER_TICK: u64 = 100_000_000;

/// A moment of the UGAS clock, or the length between two moments.
///
/// It counts units of 1/6,000,000,000 s. A 60 Hz tick is a whole number of them and so is a
/// nanosecond. So the times that authors write, such as 0.1 s, and the ends of ticks are both
/// exact, and two events are at the same instant if their numbers are equal. `f64` seconds can't do
/// that: there, 3 periods of 0.1 end after a duration of 0.3.
///
/// This is the time resolution that UGAS §9.3 rule 7 asks for: one unit, about 0.17 ns. The clock
/// runs for 97 years, then it stops. The last number stands for all later moments too, so nothing is
/// ever due at it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct Time(u64);

impl Time {
    pub const ZERO: Self = Self(0);
    pub(crate) const MAX: Self = Self(u64::MAX);

    /// The shortest period an effect may have, 1/6000 s. The resolution may not exceed a millionth
    /// of a period.
    pub const MIN_PERIOD: Self = Self(1_000_000);

    /// The nearest moment. `None` if the number is negative or not finite.
    #[must_use]
    pub fn from_seconds(seconds: f64) -> Option<Self> {
        (seconds.is_finite() && seconds >= 0.0)
            .then(|| Self(round(seconds * UNITS_PER_SECOND) as u64))
    }

    /// When this many ticks have passed.
    #[must_use]
    pub fn from_ticks(ticks: u64) -> Self {
        Self(ticks.saturating_mul(UNITS_PER_TICK))
    }

    #[must_use]
    pub fn seconds(self) -> f64 {
        self.0 as f64 / UNITS_PER_SECOND
    }

    #[must_use]
    pub fn after(self, length: Self) -> Self {
        Self(self.0.saturating_add(length.0))
    }

    /// `count` periods, rounded once. Adding a rounded period again and again would drift.
    pub(crate) fn periods(period: f64, count: u64) -> Self {
        let exact = period * UNITS_PER_SECOND;
        let whole = round(exact);
        // Zero for every period that is a whole number of units, however large the count.
        let rest = round((exact - whole) * count as f64);
        Self(
            count
                .saturating_mul(whole as u64)
                .saturating_add_signed(rest as i64),
        )
    }

    /// At least one unit: a duration above zero never ends at once.
    pub(crate) fn duration(seconds: f64) -> Option<Self> {
        let length = Self::from_seconds(seconds)?;
        (seconds > 0.0).then(|| length.max(Self(1)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: f64) -> Time {
        Time::from_seconds(seconds).unwrap()
    }

    #[test]
    fn periods_meet_the_duration_they_divide() {
        for (period, count, duration) in [
            (0.1, 3, 0.3),
            (1.0 / 60.0, 60, 1.0),
            (1.0 / 60.0, 60 * 86_400, 86_400.0),
            (0.1, 10 * 31_536_000, 31_536_000.0),
            (2.0 / 3.0, 3, 2.0),
            (2.0 / 7.0, 7, 2.0),
            (1.0 / 9.0, 9 * 3600, 3600.0),
        ] {
            assert_eq!(Time::periods(period, count), at(duration), "{period}");
        }
    }

    #[test]
    fn ticks_and_decimals_are_exact() {
        assert_eq!(Time::from_ticks(60), at(1.0));
        assert_eq!(Time::from_ticks(6), at(0.1));
        assert_eq!(Time::from_ticks(1), at(1.0 / 60.0));
        assert_eq!(at(0.3).seconds(), 0.3);
    }

    #[test]
    fn odd_numbers_make_no_time_or_the_last_one() {
        for bad in [f64::NAN, f64::INFINITY, -1.0] {
            assert_eq!(Time::from_seconds(bad), None);
        }
        assert_eq!(Time::duration(0.0), None);
        assert_eq!(Time::duration(1e-300), Some(Time(1)));
        assert_eq!(at(1e300), Time(u64::MAX));
        assert_eq!(at(1e300).after(at(1.0)), Time(u64::MAX));
        assert_eq!(Time::periods(1e300, 2), Time(u64::MAX));
        assert_eq!(Time::from_ticks(u64::MAX), Time(u64::MAX));
    }
}
