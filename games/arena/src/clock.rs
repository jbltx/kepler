use kepler_ugas::Time;

/// How far a playtest is. Its steps are in seconds, and the game counts ticks.
///
/// It adds the seconds up before it rounds. So many short steps end at the same tick as one long
/// step, and steps shorter than a tick count too.
#[derive(Clone, Debug, Default)]
pub struct ScriptClock(Time);

impl ScriptClock {
    /// Returns how many ticks have passed since the start: those nearest to the time. `None` if
    /// the number is negative or not finite, and then nothing changes.
    pub fn advance(&mut self, seconds: f64) -> Option<u64> {
        self.0 = self.0.after(Time::from_seconds(seconds)?);
        Some(kepler_math::f64::round(self.0.seconds() * 60.0) as u64)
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
