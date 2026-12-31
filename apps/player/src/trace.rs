//! What `--trace` measures of a joined run, every few seconds: how long an input takes to show in a
//! snapshot, how long a frame takes, and how far ahead of the server an input goes. If the delay
//! grows the longer a run goes (#855), these lines say which part grows.
//!
//! The delay and the count of waiting inputs are estimates, marked `~` in each line: the client
//! learns only that the server acknowledged an input, not that it ran. An input the server refused,
//! such as one that came too late, counts as shown.

use kepler_wire::Time;
use std::collections::VecDeque;

/// How often a line goes out, in microseconds.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub const EVERY: Time = 5_000_000;
/// Inputs that no snapshot showed yet, at most. Past that the oldest are forgotten, so that a
/// server that never shows them can't make the trace grow without end.
const MOST_WAITING: usize = 10_000;

/// The count, sum and largest of some measures.
#[derive(Debug, Default)]
struct Spread {
    count: u64,
    sum: u128,
    most: u64,
}

impl Spread {
    fn add(&mut self, value: u64) {
        self.count += 1;
        self.sum += u128::from(value);
        self.most = self.most.max(value);
    }

    fn mean(&self) -> Option<f64> {
        #[expect(clippy::cast_precision_loss, reason = "a mean for a person to read")]
        (self.count > 0).then(|| self.sum as f64 / self.count as f64)
    }
}

/// The measures of a joined run, on the client's clock in microseconds.
#[derive(Debug)]
pub struct Trace {
    every: Time,
    /// When the first call came, and when the current line began.
    start: Option<(Time, Time)>,
    last_frame: Option<Time>,
    frames: Spread,
    /// From the send of an input to the first snapshot that shows it ran, see [`Trace::shown`].
    delays: Spread,
    /// How many ticks an input went ahead of the newest snapshot.
    leads: Spread,
    /// The tick and the time of the inputs that no snapshot showed yet, oldest first.
    waiting: VecDeque<(u64, Time)>,
    /// How many inputs went, in all. The server acknowledges them in this order.
    inputs: u64,
}

impl Trace {
    #[must_use]
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    pub fn new(every: Time) -> Self {
        Trace {
            every: every.max(1),
            start: None,
            last_frame: None,
            frames: Spread::default(),
            delays: Spread::default(),
            leads: Spread::default(),
            waiting: VecDeque::new(),
            inputs: 0,
        }
    }

    /// A frame began `now`.
    pub fn frame(&mut self, now: Time) {
        self.start.get_or_insert((now, now));
        if let Some(last) = self.last_frame.replace(now) {
            self.frames.add(now.saturating_sub(last));
        }
    }

    /// An input for `tick` went `now`, when the newest snapshot was of tick `seen`. Call it once
    /// for each input, in the order the client numbers them.
    pub fn sent(&mut self, tick: u64, seen: Option<u64>, now: Time) {
        self.start.get_or_insert((now, now));
        self.inputs += 1;
        if let Some(seen) = seen {
            self.leads.add(tick.saturating_sub(seen));
        }
        if self.waiting.len() == MOST_WAITING {
            self.waiting.pop_front();
        }
        self.waiting.push_back((tick, now));
    }

    /// A snapshot of `tick` arrived `now`, and `pending` inputs still wait for the server's
    /// acknowledgement. The snapshot shows each input of an earlier tick that the server has.
    ///
    /// A later tick alone proves nothing: the server takes an input up to a few ticks late, at its
    /// next tick. But it receives, then ticks, then sends, so an input it had before a snapshot
    /// went in at an earlier tick than the snapshot's. An input that the server refused, such as
    /// one too late, counts as shown too: the server tells the client nothing of it, only its own
    /// log does.
    pub fn shown(&mut self, tick: u64, pending: usize, now: Time) {
        let acknowledged = self
            .inputs
            .saturating_sub(u64::try_from(pending).unwrap_or(u64::MAX));
        // The oldest waiting input is number `inputs - waiting`. Ticks and numbers of inputs never
        // go down, so the ones shown are at the front.
        while let Some(&(input, sent)) = self.waiting.front()
            && input < tick
            && self.inputs - (self.waiting.len() as u64) < acknowledged
        {
            self.delays.add(now.saturating_sub(sent));
            self.waiting.pop_front();
        }
    }

    /// The line to write `now`, once per period. It starts the next period.
    pub fn due(&mut self, now: Time) -> Option<String> {
        let (first, since) = self.start?;
        if now < since.saturating_add(self.every) {
            return None;
        }
        let ms = |micros: f64| micros / 1000.0;
        let mut line = format!("trace {:.0} s:", ms(ms((now - first) as f64)));
        match self.delays.mean() {
            Some(mean) => {
                line += &format!(
                    " input to snapshot ~{:.0} ms (most {:.0}, {} inputs),",
                    ms(mean),
                    ms(self.delays.most as f64),
                    self.delays.count
                )
            }
            None => line += " no input shown,",
        }
        match self.frames.mean() {
            Some(mean) => {
                line += &format!(
                    " frame {:.1} ms (most {:.1}, {} frames),",
                    ms(mean),
                    ms(self.frames.most as f64),
                    self.frames.count
                )
            }
            None => line += " no frame,",
        }
        if let Some(mean) = self.leads.mean() {
            line += &format!(" lead {mean:.1} ticks (most {}),", self.leads.most);
        }
        line += &format!(" ~{} waiting", self.waiting.len());
        self.start = Some((first, now));
        self.frames = Spread::default();
        self.delays = Spread::default();
        self.leads = Spread::default();
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Time = 1000;

    #[test]
    fn a_line_says_the_delays_and_frames_of_its_period() {
        let mut trace = Trace::new(5000 * MS);
        assert_eq!(trace.due(0), None, "nothing measured yet");
        trace.frame(0);
        trace.frame(16 * MS);
        trace.frame(50 * MS);
        trace.sent(10, Some(6), 20 * MS);
        trace.sent(12, Some(7), 30 * MS);
        // Tick 10 ran it, so tick 11 shows the first: 380 ms after it went.
        trace.shown(10, 0, 300 * MS);
        trace.shown(11, 0, 400 * MS);
        assert_eq!(trace.due(4999 * MS), None, "too soon");
        assert_eq!(
            trace.due(5000 * MS).unwrap(),
            "trace 5 s: input to snapshot ~380 ms (most 380, 1 inputs), frame 25.0 ms (most 34.0, \
             2 frames), lead 4.5 ticks (most 5), ~1 waiting"
        );

        // The next line has only what came since.
        trace.frame(5100 * MS);
        trace.shown(13, 0, 5200 * MS);
        assert_eq!(trace.due(9000 * MS), None);
        assert_eq!(
            trace.due(10_000 * MS).unwrap(),
            "trace 10 s: input to snapshot ~5170 ms (most 5170, 1 inputs), frame 5050.0 ms (most \
             5050.0, 1 frames), ~0 waiting"
        );
        assert_eq!(
            trace.due(15_000 * MS).unwrap(),
            "trace 15 s: no input shown, no frame, ~0 waiting"
        );
    }

    /// The server takes a late input at its next tick, so a snapshot of a later tick than the
    /// input's may come before the input ran. Only one that the server acknowledged shows it.
    #[test]
    fn a_later_tick_shows_an_input_only_once_the_server_has_it() {
        let mut trace = Trace::new(5000 * MS);
        trace.sent(10, None, 0);
        trace.sent(10, None, 0);
        trace.shown(11, 2, 100 * MS);
        trace.shown(12, 1, 200 * MS);
        assert_eq!(trace.waiting.len(), 1, "the server has only the first");
        trace.shown(13, 0, 300 * MS);
        assert_eq!(
            trace.due(5000 * MS).unwrap(),
            "trace 5 s: input to snapshot ~250 ms (most 300, 2 inputs), no frame, ~0 waiting"
        );
    }

    #[test]
    fn inputs_that_never_show_are_forgotten_past_a_limit() {
        let mut trace = Trace::new(EVERY);
        for tick in 0..(MOST_WAITING as u64 + 5) {
            trace.sent(tick, None, tick);
        }
        assert_eq!(trace.waiting.len(), MOST_WAITING);
        assert_eq!(trace.waiting.front(), Some(&(5, 5)));
    }
}
