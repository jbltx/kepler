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

    /// The shortest period an effect may run with, 1/6000 s. The resolution may not exceed a millionth
    /// of a period.
    pub const MIN_PERIOD: Self = Self(1_000_000);

    /// Whether the clock tells the executions of a period apart at this moment, so that an instance
    /// may run with it (UGAS §9.3 rule 7). Never below [`MIN_PERIOD`](Self::MIN_PERIOD), and never at
    /// the last number, where the clock has stopped.
    #[must_use]
    pub fn tells_apart(self, period: f64) -> bool {
        // Seconds, not units: rounding would lift a period just below the minimum onto it.
        self < Self::MAX && period.is_finite() && period >= Self::MIN_PERIOD.seconds()
    }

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

    /// `count` periods, at least one. Adding a rounded period again and again would drift.
    pub(crate) fn periods(period: f64, count: u64) -> Self {
        let units = period * UNITS_PER_SECOND;
        if units == round(units) {
            // Exact, however large the count.
            return Self(count.saturating_mul(units as u64));
        }
        // Rounded once, and by the same function as a duration, so that halves go the same way.
        Self::from_seconds(period * count as f64).unwrap_or(Self::MAX)
    }

    /// Zero if `earlier` is later.
    pub(crate) fn since(self, earlier: Self) -> Self {
        Self(self.0.saturating_sub(earlier.0))
    }

    /// At least one unit: a duration above zero never ends at once.
    pub(crate) fn duration(seconds: f64) -> Option<Self> {
        let length = Self::from_seconds(seconds)?;
        (seconds > 0.0).then(|| length.max(Self(1)))
    }
}

/// When a periodic effect executes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Schedule {
    pub start: Time,
    /// How much of the schedule had passed at `start`. Zero, unless a save document brought an effect
    /// that began before the clock did.
    pub age: Time,
    /// In seconds.
    pub period: f64,
}

impl Schedule {
    /// When the execution with this number is due, from 1 on.
    pub fn execution(self, number: u64) -> Time {
        match Time::periods(self.period, number) {
            Time::MAX => Time::MAX,
            due => self.start.after(due.since(self.age)),
        }
    }

    /// The time from the execution with this number until `now`, or from the beginning for 0.
    pub fn elapsed_since(self, number: u64, now: Time) -> Time {
        let elapsed = now.since(self.start).after(self.age);
        elapsed.since(Time::periods(self.period, number))
    }

    /// The number of the last execution that is due at `stop` or before, if those up to `done` are.
    /// It takes at most 64 steps, however long the time is.
    pub fn executions_until(self, done: u64, stop: Time) -> u64 {
        let (mut last, mut beyond) = (done, u64::MAX);
        while beyond - last > 1 {
            let middle = last + (beyond - last) / 2;
            let due = self.execution(middle);
            // Nothing is ever due at `MAX`.
            if due <= stop && due < Time::MAX {
                last = middle;
            } else {
                beyond = middle;
            }
        }
        last
    }

    /// This end of the effect. If an execution is due at it, but for what `f64` loses, it is moved to
    /// that execution (UGAS §9.3 rule 7).
    ///
    /// Period and duration are rounded before they get here. So the two moments can lie on two sides
    /// of a half unit, and after some days `f64` seconds are coarser than a unit.
    pub fn matched(self, end: Time) -> Time {
        let length = end.since(self.start).after(self.age);
        let count = round(length.seconds() / self.period) as u64;
        if count == 0 || end == Time::MAX {
            return end;
        }
        let execution = self.execution(count);
        // One unit for the rounding, one more for the two numbers of a document, and 8 times the
        // relative precision of `f64`. That is far less than the shortest period.
        let lost = 1 + u64::from(self.age > Time::ZERO) + (length.0 >> 50);
        if execution.0.abs_diff(end.0) <= lost {
            execution
        } else {
            end
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: f64) -> Time {
        Time::from_seconds(seconds).unwrap()
    }

    fn from_zero(period: f64) -> Schedule {
        Schedule {
            start: Time::ZERO,
            age: Time::ZERO,
            period,
        }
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

    /// Periods from the shortest one to days, and counts from one to millions.
    fn many() -> impl Iterator<Item = (u64, u64)> {
        (0..40_000u64).map(|i| {
            let mixed = i.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let size = 1 << (i % 20);
            (mixed >> 44, 1 + (mixed & 0xF_FFFF) % size)
        })
    }

    #[test]
    fn one_period_is_as_long_as_its_duration() {
        let mut halves = 0;
        for (n, _) in many() {
            let odd = (2 * n + 1) as f64;
            for period in [
                odd / 2048.0,
                odd / 4096.0,
                odd * 2.5e-10 + 0.001,
                odd / 7000.0,
                odd * 1e-4,
                odd * 1e3,
                odd * 1e300,
            ] {
                let units = period * UNITS_PER_SECOND;
                halves += u32::from(units - units.floor() == 0.5);
                assert_eq!(Time::periods(period, 1), at(period), "{period}");
            }
        }
        assert!(halves > 40_000, "{halves}");
    }

    #[test]
    fn many_periods_are_as_long_as_their_duration() {
        let mut halves = 0;
        for (n, count) in many() {
            // Both numbers are exact, and so is their product.
            let period = (2 * n + 1) as f64 / 2048.0;
            let duration = period * count as f64;
            let units = duration * UNITS_PER_SECOND;
            halves += u32::from(units - units.floor() == 0.5);
            assert_eq!(
                Time::periods(period, count),
                at(duration),
                "{count} * {period}"
            );
        }
        assert!(halves > 10_000, "{halves}");
    }

    /// The nearest `f64` to a decimal is what an author writes.
    #[test]
    fn a_duration_meets_its_last_execution() {
        let mut moved = 0;
        for (n, count) in many() {
            for (period, scale) in [
                // Quarters of a nanosecond, which make half units.
                (800_000 + 2 * n + 1, 4_000_000_000u64),
                (2 + n, 10_000),
                (1 + n, 700),
                (1 + n, 60),
            ] {
                let duration = at((period * count) as f64 / scale as f64);
                let period = period as f64 / scale as f64;
                let executions = Time::periods(period, count);
                assert_eq!(
                    from_zero(period).matched(duration),
                    executions,
                    "{count} * {period}"
                );
                moved += u32::from(duration != executions);
            }
        }
        assert!(moved > 100, "{moved}");
    }

    #[test]
    fn other_durations_stay_as_they_are() {
        for (duration, period) in [
            (0.25, 0.1),
            (0.05, 0.1),
            (0.299_999_999, 0.1),
            (0.300_000_001, 0.1),
            (1e300, 0.1),
            (1e300, 1e300),
            (1.0, 1e300),
        ] {
            assert_eq!(
                from_zero(period).matched(at(duration)),
                at(duration),
                "{duration}"
            );
        }
    }

    /// A whole number of units can still be more than the clock holds.
    #[test]
    fn a_period_beyond_the_clock_is_its_last_moment() {
        assert_eq!(Time::periods(6e9, 1), Time::MAX);
        assert_eq!(Time::periods(12e9, 3), Time::MAX);
    }

    /// Before the first period, no execution is due that an end could meet.
    #[test]
    fn an_end_before_the_first_period_stays() {
        assert_eq!(from_zero(1.0).matched(Time(1)), Time(1));
    }

    /// An instance of a document has two rounded numbers, so its end may lie two units from an
    /// execution. Without a document, one unit is all that rounding loses.
    #[test]
    fn a_document_moves_an_end_by_two_units_and_no_more() {
        let resumed = Schedule {
            start: Time::ZERO,
            age: at(0.5),
            period: 1.0,
        };
        let execution = at(0.5);
        for off in [1, 2] {
            assert_eq!(resumed.matched(Time(execution.0 + off)), execution, "{off}");
            assert_eq!(resumed.matched(Time(execution.0 - off)), execution, "{off}");
        }
        let far = Time(execution.0 + 3);
        assert_eq!(resumed.matched(far), far);

        let fresh = from_zero(1.0);
        assert_eq!(fresh.matched(Time(at(1.0).0 + 1)), at(1.0));
        let far = Time(at(1.0).0 + 2);
        assert_eq!(fresh.matched(far), far);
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

    /// Counting one by one is the definition.
    #[test]
    fn counted_executions_are_those_that_are_due() {
        for (n, _) in many().take(300) {
            let period = (1 + n) as f64 / 7e5;
            let schedule = Schedule {
                start: at(1.0),
                age: at(period * 3.5),
                period,
            };
            for stop in [0.9, 1.0, 1.0 + period / 2.0, 2.0, 1.0 + period * 40.0] {
                let stop = at(stop);
                let slow = (4..).take_while(|n| schedule.execution(*n) <= stop).count();
                let fast = schedule.executions_until(3, stop) - 3;
                assert_eq!(fast, slow as u64, "{period}");
            }
        }
        let shortest = from_zero(1.0 / 6000.0);
        let all = shortest.executions_until(0, Time::MAX);
        assert_eq!(all, (u64::MAX - 1) / 1_000_000);
    }

    #[test]
    fn a_period_just_below_the_minimum_is_too_short() {
        let shortest = 1.0 / 6000.0;
        assert!(Time::ZERO.tells_apart(shortest));
        // Rounds to the minimum in units, but is shorter.
        let below = 0.000_166_666_65;
        assert_eq!(at(below), Time::MIN_PERIOD);
        assert!(!Time::ZERO.tells_apart(below));
        assert!(!Time::ZERO.tells_apart(f64::from_bits(shortest.to_bits() - 1)));
        assert!(Time::ZERO.tells_apart(1.0));
        assert!(!Time::MAX.tells_apart(1.0));
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0] {
            assert!(!Time::ZERO.tells_apart(bad), "{bad}");
        }
    }
}
