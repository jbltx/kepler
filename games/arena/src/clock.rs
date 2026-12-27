use kepler_ugas::Time;

/// How far a playtest is. Its steps are in seconds, and the game counts ticks.
///
/// It adds the seconds up before it rounds. So many short steps end at the same tick as one long
/// step, and steps shorter than a tick count too.
#[derive(Clone, Debug, Default)]
pub struct ScriptClock(Time);

impl ScriptClock {
    /// Returns how many ticks have passed since the start: those nearest to the time, and the later
    /// one of two. `None` if the number is negative or not finite, and then nothing changes.
    pub fn advance(&mut self, seconds: f64) -> Option<u64> {
        self.0 = self.0.after(Time::from_seconds(seconds)?);
        let near = kepler_math::f64::round(self.0.seconds() * 60.0) as u64;
        // Seconds in floating point can be a bit off, and that matters at a half tick. `Time` is
        // exact, and half a tick is a whole number of its units.
        let half = Time::from_seconds(0.5 / 60.0).expect("a time");
        let is_reached = |tick: u64| {
            let before = tick.checked_sub(1).map(Time::from_ticks);
            before.is_none_or(|before| self.0 >= before.after(half))
        };
        let ticks = [near + 1, near, near.saturating_sub(1)];
        ticks.into_iter().find(|tick| is_reached(*tick))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ticks(steps: impl IntoIterator<Item = f64>) -> Vec<u64> {
        let mut clock = ScriptClock::default();
        let steps = steps.into_iter();
        steps.map(|s| clock.advance(s).unwrap()).collect()
    }

    #[test]
    fn many_short_steps_are_as_long_as_one() {
        for (count, seconds, want) in [
            (100, 0.01, 60),
            (1000, 0.005, 300),
            (60, 1.0 / 60.0, 60),
            (7, 1.0 / 7.0, 60),
            (864_000, 0.1, 5_184_000),
        ] {
            let last = ticks(std::iter::repeat_n(seconds, count)).pop();
            assert_eq!(last, Some(want), "{count} times {seconds}");
        }
    }

    #[test]
    fn half_a_tick_goes_to_the_later_one() {
        // 1.025 * 60.0 is a bit less than 61.5.
        assert_eq!(ticks([1.025]), [62]);
        for half in 0..20_000_u64 {
            let seconds = (2 * half + 1) as f64 / 120.0;
            assert_eq!(ticks([seconds]), [half + 1], "{seconds}");
            assert_eq!(ticks([seconds - 1e-9]), [half], "just before {seconds}");
        }
    }

    #[test]
    fn a_long_time_is_exact_too() {
        // 63 years. Twice that is more than the clock has.
        let long = 2_000_000_000.0;
        assert_eq!(
            ticks([long, 0.0083, 0.0001]),
            [120_000_000_000, 120_000_000_000, 120_000_000_001]
        );
    }

    #[test]
    fn a_step_shorter_than_a_tick_counts() {
        assert_eq!(ticks([0.005; 7]), [0, 1, 1, 1, 2, 2, 2]);
    }

    #[test]
    fn a_step_that_is_no_time_changes_nothing() {
        let mut clock = ScriptClock::default();
        assert_eq!(clock.advance(0.5), Some(30));
        for bad in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(clock.advance(bad), None);
        }
        assert_eq!(clock.advance(0.0), Some(30));
    }
}
