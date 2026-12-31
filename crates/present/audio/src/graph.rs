//! An audio graph: voices play clips into buses, buses run through their blocks into the bus they
//! feed and into their sends, and the master bus runs through a limiter to the output.
//!
//! A bus feeds and sends only to buses made before it, so the graph has no loop, and one pass from
//! the newest bus to the master mixes a frame. Times are in samples, counted from the first frame
//! the graph renders: something that starts at sample `n` is heard first in frame `n`, exactly.
//! [`Graph::sample_of`] turns a tick of the game, such as that of a cue, into such a sample.

use crate::dsp::{Biquad, Delay, Envelope, Limiter, pan};
use std::collections::BTreeMap;
use std::sync::Arc;

/// Mono samples at the rate of the graph, from -1 to 1.
pub type Clip = Arc<[f32]>;

/// A bus of a [`Graph`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BusId(usize);

/// What all buses end in. Its limiter keeps the output within -1 and 1.
pub const MASTER: BusId = BusId(0);

/// A voice of a [`Graph`]: one clip that plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct VoiceId(u64);

/// How a clip plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Play {
    pub bus: BusId,
    pub gain: f32,
    /// From -1 (left) to 1 (right), see [`pan`].
    pub pan: f32,
    /// From the start again at its end, until it stops.
    pub looping: bool,
    /// Without one, the clip starts and stops at full level.
    pub envelope: Option<Envelope>,
    /// How fast the clip plays: 2 is an octave up and twice as fast. Above 0.
    pub pitch: f32,
}

impl Default for Play {
    fn default() -> Self {
        Self {
            bus: MASTER,
            gain: 1.0,
            pan: 0.0,
            looping: false,
            envelope: None,
            pitch: 1.0,
        }
    }
}

/// How a voice changes its gain, pan and pitch, see [`Graph::steer`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Steer {
    pub gain: f32,
    pub pan: f32,
    pub pitch: f32,
}

/// A change of gain and pan glides over this part of a second, without a click.
const GLIDE: u32 = 100;

struct Voice {
    clip: Clip,
    play: Play,
    start: u64,
    stop: Option<u64>,
    /// Where in the clip, in its samples. A whole number while the pitch is 1.
    read: f64,
    /// Of the left and the right channel, from the pan.
    sides: (f32, f32),
    glide: Option<Glide>,
}

/// The way of a voice's gain and sides to new ones, a step each sample.
struct Glide {
    gain: f32,
    sides: (f32, f32),
    steps: u32,
}

impl Voice {
    /// The sample at `now`, or `None` once the voice is over.
    fn sample(&self, now: u64) -> Option<f32> {
        if now < self.start {
            // A voice stopped before it starts is over at its stop, not at its start.
            return match self.stop {
                Some(stop) if now >= stop => None,
                _ => Some(0.0),
            };
        }
        let age = now - self.start;
        let length = self.clip.len();
        if length == 0 || (!self.play.looping && self.read >= length as f64) {
            return None;
        }
        let level = match (self.stop, self.play.envelope) {
            (Some(stop), _) if now >= stop && stop <= self.start => return None,
            (Some(stop), None) if now >= stop => return None,
            (Some(stop), Some(envelope)) if now >= stop => {
                envelope.released(stop - self.start, now - stop)?
            }
            (_, Some(envelope)) => envelope.held(age),
            (_, None) => 1.0,
        };
        Some(self.at(length) * level * self.play.gain)
    }

    /// The clip at [`Voice::read`], between two samples on a line. Past the end of a clip that
    /// doesn't loop is silence.
    fn at(&self, length: usize) -> f32 {
        let whole = self.read.floor();
        // In u64, not usize: on wasm32 a usize saturates after 2^32 samples, about 25 hours at
        // 48 kHz, and a clip that doesn't loop may be read that far past its end.
        let at = (whole as u64 % length as u64) as usize;
        let part = (self.read - whole) as f32;
        if part == 0.0 {
            return self.clip[at];
        }
        let next = if at + 1 < length {
            self.clip[at + 1]
        } else if self.play.looping {
            self.clip[0]
        } else {
            0.0
        };
        self.clip[at] + (next - self.clip[at]) * part
    }

    /// After a frame: on in the clip once it started, and a step of a glide.
    fn advance(&mut self, now: u64) {
        if now >= self.start {
            self.read += f64::from(self.play.pitch);
            // A loop stays within its clip, so that its place keeps every bit on every platform.
            let length = self.clip.len() as f64;
            if self.play.looping && length > 0.0 && self.read >= length {
                self.read %= length;
            }
        }
        if let Some(glide) = &mut self.glide {
            let steps = glide.steps as f32;
            self.play.gain += (glide.gain - self.play.gain) / steps;
            self.sides.0 += (glide.sides.0 - self.sides.0) / steps;
            self.sides.1 += (glide.sides.1 - self.sides.1) / steps;
            glide.steps -= 1;
            if glide.steps == 0 {
                self.play.gain = glide.gain;
                self.sides = glide.sides;
                self.glide = None;
            }
        }
    }
}

struct Bus {
    gain: f32,
    /// `None` for the master.
    output: Option<BusId>,
    sends: Vec<(BusId, f32)>,
    /// One per channel.
    filters: Vec<[Biquad; 2]>,
    delay: Option<[Delay; 2]>,
    input: [f32; 2],
}

impl Bus {
    fn new(output: Option<BusId>) -> Self {
        Self {
            gain: 1.0,
            output,
            sends: vec![],
            filters: vec![],
            delay: None,
            input: [0.0; 2],
        }
    }

    fn process(&mut self) -> [f32; 2] {
        let mut frame = std::mem::take(&mut self.input);
        for pair in &mut self.filters {
            for (channel, filter) in frame.iter_mut().zip(pair) {
                *channel = filter.process(*channel);
            }
        }
        if let Some(delay) = &mut self.delay {
            for (channel, line) in frame.iter_mut().zip(delay) {
                *channel = line.process(*channel);
            }
        }
        frame.map(|channel| channel * self.gain)
    }
}

/// Buses and the voices that play into them. Stereo out.
pub struct Graph {
    rate: u32,
    ticks: u32,
    now: u64,
    buses: Vec<Bus>,
    voices: BTreeMap<VoiceId, Voice>,
    next: u64,
    limiter: Limiter,
}

impl Graph {
    /// A graph of `rate` samples a second for a game of `ticks` ticks a second, with only
    /// [`MASTER`]. Its limiter holds the output at 1, and gives the gain back over 50 ms.
    #[must_use]
    pub fn new(rate: u32, ticks: u32) -> Self {
        Self {
            rate,
            ticks: ticks.max(1),
            now: 0,
            buses: vec![Bus::new(None)],
            voices: BTreeMap::new(),
            next: 0,
            limiter: Limiter::new(1.0, u64::from(rate / 20)),
        }
    }

    #[must_use]
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The sample of the next frame to render.
    #[must_use]
    pub fn now(&self) -> u64 {
        self.now
    }

    /// The first sample of a tick of the game: tick 0 is sample 0.
    #[must_use]
    pub fn sample_of(&self, tick: u64) -> u64 {
        let sample = u128::from(tick) * u128::from(self.rate) / u128::from(self.ticks);
        u64::try_from(sample).unwrap_or(u64::MAX)
    }

    /// A new bus that feeds `output`.
    ///
    /// # Panics
    /// If `output` is not a bus of this graph.
    pub fn bus(&mut self, output: BusId) -> BusId {
        assert!(output.0 < self.buses.len(), "no bus {output:?}");
        self.buses.push(Bus::new(Some(output)));
        BusId(self.buses.len() - 1)
    }

    /// Sends `amount` of what `from` gives to `to` too, such as to a bus with an echo.
    ///
    /// # Errors
    /// If `to` is not older than `from`: that could make a loop.
    pub fn send(&mut self, from: BusId, to: BusId, amount: f32) -> Result<(), String> {
        if to >= from || from.0 >= self.buses.len() {
            return Err(format!(
                "{from:?} can send only to a bus made before it, not {to:?}"
            ));
        }
        self.buses[from.0].sends.push((to, amount));
        Ok(())
    }

    /// The gain of a bus, after its blocks.
    pub fn set_gain(&mut self, bus: BusId, gain: f32) {
        self.buses[bus.0].gain = gain;
    }

    /// Adds a filter to a bus, after those it has. Each channel gets its own copy.
    pub fn filter(&mut self, bus: BusId, filter: Biquad) {
        self.buses[bus.0].filters.push([filter; 2]);
    }

    /// Gives a bus a delay line after its filters, in place of the one it had.
    pub fn delay(&mut self, bus: BusId, samples: usize, feedback: f32) {
        let line = Delay::new(samples, feedback);
        self.buses[bus.0].delay = Some([line.clone(), line]);
    }

    /// Plays `clip` from sample `at`, or from the next frame if that is gone.
    ///
    /// # Panics
    /// If the pitch is not finite and above 0.
    pub fn play(&mut self, clip: Clip, play: Play, at: u64) -> VoiceId {
        assert_pitch(play.pitch);
        let id = VoiceId(self.next);
        self.next += 1;
        let voice = Voice {
            clip,
            play,
            start: at.max(self.now),
            stop: None,
            read: 0.0,
            sides: pan(play.pan),
            glide: None,
        };
        self.voices.insert(id, voice);
        id
    }

    /// Moves a voice to a new gain and pan over a hundredth of a second, and plays it at a new
    /// pitch from the next frame on, such as when what makes the sound moves. Nothing happens to a
    /// voice that is over.
    ///
    /// # Panics
    /// If the pitch is not finite and above 0.
    pub fn steer(&mut self, voice: VoiceId, steer: Steer) {
        assert_pitch(steer.pitch);
        let steps = (self.rate / GLIDE).max(1);
        if let Some(voice) = self.voices.get_mut(&voice) {
            voice.play.pan = steer.pan;
            voice.play.pitch = steer.pitch;
            voice.glide = Some(Glide {
                gain: steer.gain,
                sides: pan(steer.pan),
                steps,
            });
        }
    }

    /// Whether a voice plays or waits to.
    #[must_use]
    pub fn has(&self, voice: VoiceId) -> bool {
        self.voices.contains_key(&voice)
    }

    /// Lets go of a voice at sample `at`, or at the next frame if that is gone. Its envelope's
    /// release follows. Nothing happens to a voice that is over.
    pub fn stop(&mut self, voice: VoiceId, at: u64) {
        let now = self.now;
        if let Some(voice) = self.voices.get_mut(&voice) {
            let at = at.max(now);
            voice.stop = Some(voice.stop.map_or(at, |stop| stop.min(at)));
        }
    }

    /// How many voices play or wait to.
    #[must_use]
    pub fn voices(&self) -> usize {
        self.voices.len()
    }

    /// Fills `out` with frames, left and right in turn.
    ///
    /// # Panics
    /// If `out` holds half a frame: an odd number of samples.
    pub fn render(&mut self, out: &mut [f32]) {
        let (frames, rest) = out.as_chunks_mut::<2>();
        assert!(
            rest.is_empty(),
            "{} samples are not whole frames",
            out.len()
        );
        for frame in frames {
            *frame = self.frame();
        }
    }

    fn frame(&mut self) -> [f32; 2] {
        let now = self.now;
        let buses = &mut self.buses;
        self.voices.retain(|_, voice| {
            let Some(sample) = voice.sample(now) else {
                return false;
            };
            let (left, right) = voice.sides;
            let input = &mut buses[voice.play.bus.0].input;
            input[0] += sample * left;
            input[1] += sample * right;
            voice.advance(now);
            true
        });
        for at in (1..buses.len()).rev() {
            let frame = buses[at].process();
            if let Some(output) = buses[at].output {
                feed(&mut buses[output.0], frame, 1.0);
            }
            for send in 0..buses[at].sends.len() {
                let (to, amount) = buses[at].sends[send];
                feed(&mut buses[to.0], frame, amount);
            }
        }
        let master = buses[MASTER.0].process();
        self.now += 1;
        self.limiter.process(master)
    }
}

fn assert_pitch(pitch: f32) {
    assert!(
        pitch.is_finite() && pitch > 0.0,
        "a voice needs a finite pitch above 0, not {pitch}"
    );
}

fn feed(bus: &mut Bus, frame: [f32; 2], amount: f32) {
    bus.input[0] += frame[0] * amount;
    bus.input[1] += frame[1] * amount;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn voice(looping: bool, pitch: f32) -> Voice {
        Voice {
            clip: Arc::from([0.0, 0.25, 0.5, 0.75, 1.0, 0.5, 0.0]),
            play: Play {
                looping,
                pitch,
                ..Play::default()
            },
            start: 0,
            stop: None,
            read: 0.0,
            sides: (1.0, 1.0),
            glide: None,
        }
    }

    #[test]
    fn a_loop_keeps_its_place_within_the_clip() {
        for pitch in [1.0, 1.5, 2.0] {
            let mut voice = voice(true, pitch);
            for now in 0..100 {
                voice.advance(now);
                assert!(voice.read < 7.0, "pitch {pitch}: read {}", voice.read);
            }
        }
    }

    #[test]
    fn far_past_its_end_the_place_in_a_clip_does_not_saturate() {
        // 2^32 + 3 samples in: past where a usize saturates on wasm32.
        let past = (1u64 << 32) + 3;
        let at = (past % 7) as usize;
        let mut voice = voice(false, 1.0);
        voice.read = past as f64;
        assert_eq!(voice.at(7), voice.clip[at]);
        voice.read = past as f64 + 0.5;
        let between = voice.clip[at] + (voice.clip[at + 1] - voice.clip[at]) * 0.5;
        assert_eq!(voice.at(7), between);
    }
}
