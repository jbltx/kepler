use std::time::Duration;

/// A slow frame may be followed by this many ticks at once. If even that isn't enough, the scene
/// runs slower than real time. Without a limit, a machine that can't keep up would owe more ticks
/// after each frame, and stop.
const MOST_AT_ONCE: u32 = 5;

/// Nobody saw a frame for longer than this? Then it was a break and not a slow frame, for example
/// because the system stopped the program. The scene goes on from where it was.
const BREAK: Duration = Duration::from_millis(500);

/// 60 of these are a nanosecond. A tick is no whole number of nanoseconds, and rounding would let
/// the clock drift.
const PER_TICK: u64 = 1_000_000_000;

/// Says when a tick is due, whatever the frame rate is.
#[derive(Default)]
pub struct Clock {
    /// Time that passed since the last tick.
    owed: u64,
}

impl Clock {
    /// How many ticks to run after this much time.
    pub fn advance(&mut self, elapsed: Duration) -> u32 {
        if elapsed > BREAK {
            // Not zero, or a machine where each frame takes this long would stand still.
            return 1;
        }
        let most = PER_TICK * u64::from(MOST_AT_ONCE);
        let elapsed = u64::try_from(elapsed.as_nanos()).unwrap_or(u64::MAX);
        self.owed = self.owed.saturating_add(elapsed.saturating_mul(60));
        self.owed = self.owed.min(most);
        let ticks = self.owed / PER_TICK;
        self.owed %= PER_TICK;
        u32::try_from(ticks).expect("at most MOST_AT_ONCE")
    }

    /// How far we are on the way from the last tick to the next: 0 to 1.
    #[allow(clippy::cast_precision_loss)] // Nobody sees a billionth of a tick.
    pub fn part(&self) -> f32 {
        self.owed as f32 / PER_TICK as f32
    }

    /// Makes the next tick due now.
    pub fn hurry(&mut self) {
        self.owed = PER_TICK;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixty_ticks_a_second_at_any_frame_rate() {
        for rate in [24, 60, 75, 120, 144, 1000] {
            let mut clock = Clock::default();
            let frame = Duration::from_secs(1) / rate;
            let ticks: u32 = (0..rate * 100).map(|_| clock.advance(frame)).sum();
            // A frame is rounded down to nanoseconds, so the last tick may still be missing.
            assert!((5999..=6000).contains(&ticks), "{rate}: {ticks}");
            assert!((0.0..=1.0).contains(&clock.part()));
        }
    }

    #[test]
    fn a_long_break_is_not_caught_up() {
        let mut clock = Clock::default();
        for long in [Duration::from_secs(10), Duration::MAX] {
            clock.advance(Duration::from_millis(10));
            let part = clock.part();
            assert_eq!(clock.advance(long), 1);
            assert_eq!(clock.part().to_bits(), part.to_bits());
            assert_eq!(clock.advance(Duration::ZERO), 0);
        }
    }

    #[test]
    fn a_slow_frame_is_caught_up_a_bit() {
        let mut clock = Clock::default();
        assert_eq!(clock.advance(Duration::from_millis(51)), 3);
        assert_eq!(clock.advance(BREAK), MOST_AT_ONCE);
        assert_eq!(clock.advance(Duration::ZERO), 0);
    }
}
