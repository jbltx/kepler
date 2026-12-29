//! The client's estimate of the server's clock.
//!
//! Each ping that comes back gives a round trip and the server's time somewhere inside it. The
//! sample with the shortest round trip of the last [`SAMPLES`] has the least room for error, so the
//! estimate takes that one and assumes the answer came halfway.

use crate::Time;
use crate::message::Welcome;
use std::collections::VecDeque;

/// How many recent samples the clock keeps. Older ones may come from another route or load.
pub const SAMPLES: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    round_trip: Time,
    /// The server's time minus the client's, when the answer arrived.
    offset: i128,
}

/// The server's clock as the client sees it, in microseconds.
#[derive(Clone, Debug)]
pub struct Clock {
    tick_micros: u32,
    tick: u64,
    tick_time: Time,
    samples: VecDeque<Sample>,
}

impl Clock {
    /// A clock from the welcome, which answered the hello sent at `welcome.sent` and arrived `now`.
    /// None if the hello was sent after `now`: such a welcome gives no sample, and every estimate
    /// needs one.
    pub(crate) fn new(welcome: &Welcome, now: Time) -> Option<Self> {
        if now < welcome.sent {
            return None;
        }
        let mut clock = Clock {
            tick_micros: welcome.tick_micros.max(1),
            tick: welcome.tick,
            tick_time: welcome.tick_time,
            samples: VecDeque::new(),
        };
        clock.sample(welcome.sent, welcome.time, now);
        Some(clock)
    }

    /// Adds what a pong says: it answered a ping sent at `sent`, the server's clock read `time`,
    /// and it arrived `now`. A pong from the future, which a hostile server could send, is
    /// ignored.
    pub(crate) fn sample(&mut self, sent: Time, time: Time, now: Time) {
        let Some(round_trip) = now.checked_sub(sent) else {
            return;
        };
        let offset = i128::from(time) + i128::from(round_trip / 2) - i128::from(now);
        if self.samples.len() == SAMPLES {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample { round_trip, offset });
    }

    fn best(&self) -> Sample {
        *self
            .samples
            .iter()
            .min_by_key(|s| s.round_trip)
            .expect("the welcome's sample")
    }

    /// The shortest round trip of the recent samples.
    #[must_use]
    pub fn round_trip(&self) -> Time {
        self.best().round_trip
    }

    /// The server's time when the client's is `now`, 0 if that would be before the server's 0.
    #[must_use]
    pub fn server_time(&self, now: Time) -> Time {
        let time = i128::from(now) + self.best().offset;
        Time::try_from(time.max(0)).unwrap_or(Time::MAX)
    }

    /// The tick the server runs when the client's time is `now`: the last tick it started. Before
    /// the tick in the welcome it is that tick, and it stops at `u64::MAX`.
    #[must_use]
    pub fn server_tick(&self, now: Time) -> u64 {
        let since = self.server_time(now).saturating_sub(self.tick_time);
        self.tick
            .saturating_add(since / u64::from(self.tick_micros))
    }

    /// How long a tick takes, in microseconds.
    #[must_use]
    pub fn tick_micros(&self) -> u32 {
        self.tick_micros
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Player;

    fn welcome(sent: Time, time: Time) -> Welcome {
        Welcome {
            player: Player(0),
            tick_micros: 1000,
            tick: 10,
            tick_time: 10_000,
            sent,
            time,
        }
    }

    #[test]
    fn the_welcome_gives_the_first_estimate() {
        // Sent at 100, the server read 20_050 halfway, and it arrived at 200.
        let clock = Clock::new(&welcome(100, 20_050), 200).unwrap();
        assert_eq!(clock.round_trip(), 100);
        assert_eq!(clock.server_time(200), 20_100);
        assert_eq!(clock.server_tick(200), 20);
        assert_eq!(clock.server_tick(1099), 20);
        assert_eq!(clock.server_tick(1100), 21);
        assert_eq!(clock.tick_micros(), 1000);
    }

    #[test]
    fn the_shortest_round_trip_wins() {
        let mut clock = Clock::new(&welcome(0, 500), 1000).unwrap();
        // A slow answer: it says the server is 300 ahead.
        clock.sample(1000, 4000, 5000);
        assert_eq!(clock.round_trip(), 1000);
        assert_eq!(clock.server_time(1000), 1000);
        // A fast one: 100 there and back, the server 700 ahead.
        clock.sample(5000, 5750, 5100);
        assert_eq!(clock.round_trip(), 100);
        assert_eq!(clock.server_time(6000), 6700);
    }

    #[test]
    fn old_samples_are_forgotten() {
        let mut clock = Clock::new(&welcome(0, 0), 0).unwrap();
        assert_eq!(clock.round_trip(), 0);
        for i in 1..=SAMPLES as u64 {
            clock.sample(i * 100, i * 100, i * 100 + 50);
        }
        assert_eq!(clock.round_trip(), 50);
    }

    #[test]
    fn a_pong_from_the_future_is_ignored() {
        let mut clock = Clock::new(&welcome(0, 0), 100).unwrap();
        clock.sample(500, 0, 200);
        assert_eq!(clock.round_trip(), 100);
    }

    #[test]
    fn before_the_servers_zero_and_its_tick() {
        // The server is 1000 behind.
        let clock = Clock::new(&welcome(1000, 0), 1000).unwrap();
        assert_eq!(clock.server_time(500), 0);
        assert_eq!(clock.server_tick(500), 10);
        let far = Clock::new(&welcome(0, Time::MAX), 0).unwrap();
        assert_eq!(far.server_time(Time::MAX), Time::MAX);
    }

    #[test]
    fn a_welcome_from_the_future_gives_no_clock() {
        assert!(Clock::new(&welcome(500, 0), 499).is_none());
        assert!(Clock::new(&welcome(500, 0), 500).is_some());
    }

    #[test]
    fn the_tick_stops_at_the_last_one() {
        let late = Welcome {
            tick: u64::MAX - 1,
            ..welcome(0, 0)
        };
        let clock = Clock::new(&late, 0).unwrap();
        assert_eq!(clock.server_tick(1_000_000), u64::MAX);
    }
}
