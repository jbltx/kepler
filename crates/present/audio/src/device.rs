//! A device, through rodio.

use crate::dsp::Envelope;
use crate::space::{Listener, Point, Scene, Space};
use crate::{Action, Clip, Files, Graph, Play, RATE, Sounds, VoiceId, synthesize};
use rodio::source::UniformSourceIterator;
use rodio::{Decoder, MixerDeviceSink, Source, buffer::SamplesBuffer, mixer::Mixer};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::num::NonZero;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Where the mix goes: the sound card, or in a test a bare [`Mixer`] that the test reads itself.
pub(crate) trait Output: Send {
    fn mixer(&self) -> &Mixer;
}

impl Output for MixerDeviceSink {
    fn mixer(&self) -> &Mixer {
        MixerDeviceSink::mixer(self)
    }
}

/// The default sound card. The only code that needs one, so CI, without a card, skips just this.
pub(crate) fn default_output() -> Result<Box<dyn Output>, String> {
    let mut sink =
        rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| format!("no sound: {e}"))?;
    // It would print to the terminal when the player ends.
    sink.log_on_drop(false);
    Ok(Box::new(sink))
}

pub(crate) struct Device {
    /// Plays while it lives.
    _output: Box<dyn Output>,
    mix: Mix,
}

impl Device {
    pub(crate) fn new(
        output: Box<dyn Output>,
        sounds: &Sounds,
        files: &Files,
    ) -> (Self, Vec<String>) {
        let (mix, problems) = Mix::new(output.mixer().clone(), sounds, files);
        let device = Self {
            _output: output,
            mix,
        };
        (device, problems)
    }

    pub(crate) fn act(&mut self, action: &Action, from: Option<u64>, id: Option<u64>) {
        self.mix.act(action, from, id);
    }

    pub(crate) fn fade(&mut self, id: u64) {
        self.mix.fade(id);
    }

    pub(crate) fn place(
        &mut self,
        listener: Listener,
        emitters: &BTreeMap<u64, Point>,
        seconds: f32,
    ) {
        self.mix.place(listener, emitters, seconds);
    }

    pub(crate) fn set_space(&mut self, space: Space) {
        self.mix.scene = Scene::new(space);
    }

    pub(crate) fn forget(&mut self) {
        self.mix.scene.clear();
    }
}

/// What plays, on any mixer: a [`Graph`] that one source on the mixer renders. Apart from the
/// device, so that a test hears it on a machine without one, such as CI.
struct Mix {
    graph: Arc<Mutex<Graph>>,
    /// By file name, decoded once.
    clips: BTreeMap<String, Clip>,
    loops: BTreeMap<String, VoiceId>,
    scene: Scene,
    /// The voices that sound from an emitter: which, and the volume of the sound.
    placed: BTreeMap<VoiceId, (u64, f32)>,
    /// The sounds that play once and have a name, by it.
    named: BTreeMap<u64, VoiceId>,
}

/// The game's ticks a second, as a game usually runs them. The device plays each cue when it hears it, so
/// this only says what a tick is for the graph.
const TICKS: u32 = 60;

/// A loop fades out over 10 ms when it stops, without a click.
const LOOP: Envelope = Envelope {
    attack: 0,
    decay: 0,
    sustain: 1.0,
    release: RATE as u64 / 100,
};

/// A sound that plays once fades out over 60 ms if it is told to: soon gone, and not cut off.
const ONCE: Envelope = Envelope {
    release: RATE as u64 * 6 / 100,
    ..LOOP
};

impl Mix {
    fn new(mixer: Mixer, sounds: &Sounds, files: &Files) -> (Self, Vec<String>) {
        let mut problems = vec![];
        let mut clips = BTreeMap::new();
        for sound in sounds.iter() {
            let file = files.iter().find(|(name, _)| *name == sound.file);
            let clip = match file.map(|(_, bytes)| decode(bytes)) {
                Some(Ok(clip)) => clip,
                Some(Err(e)) => {
                    problems.push(format!("{}: {e}", sound.file));
                    synthesize(sound.placeholder).into()
                }
                None => synthesize(sound.placeholder).into(),
            };
            clips.insert(sound.file.clone(), clip);
        }
        let graph = Arc::new(Mutex::new(Graph::new(RATE, TICKS)));
        mixer.add(Render::new(Arc::clone(&graph)));
        let mix = Self {
            graph,
            clips,
            loops: BTreeMap::new(),
            scene: Scene::new(Space::default()),
            placed: BTreeMap::new(),
            named: BTreeMap::new(),
        };
        (mix, problems)
    }

    /// `from` is the emitter the sound comes from, and `id` the name of one that plays once, if any.
    fn act(&mut self, action: &Action, from: Option<u64>, id: Option<u64>) {
        let mut graph = self.graph.lock().unwrap_or_else(PoisonError::into_inner);
        let now = graph.now();
        // A loop is one for all who hold it, such as two units in a burn: it can't follow one of them,
        // so it plays from the listener.
        let from = from.filter(|_| !matches!(action, Action::Start(_)));
        // A sound from an emitter that the scene doesn't know yet plays from the listener.
        let heard = from.and_then(|from| self.scene.hear(from));
        let placed = |play: Play| match heard {
            Some(steer) => Play {
                gain: play.gain * steer.gain,
                pan: steer.pan,
                pitch: steer.pitch,
                ..play
            },
            None => play,
        };
        let volume = match action {
            Action::Play(sound) | Action::Start(sound) | Action::Stop(sound) => sound.volume,
        };
        let voice = match action {
            Action::Play(sound) => {
                let play = Play {
                    gain: sound.volume,
                    envelope: Some(ONCE),
                    ..Play::default()
                };
                let voice = graph.play(Arc::clone(&self.clips[&sound.file]), placed(play), now);
                if let Some(id) = id {
                    self.named.retain(|_, voice| graph.has(*voice));
                    self.named.insert(id, voice);
                }
                voice
            }
            Action::Start(sound) => {
                let play = Play {
                    gain: sound.volume,
                    looping: true,
                    envelope: Some(LOOP),
                    ..Play::default()
                };
                let voice = graph.play(Arc::clone(&self.clips[&sound.file]), placed(play), now);
                if let Some(old) = self.loops.insert(sound.file.clone(), voice) {
                    graph.stop(old, now);
                }
                voice
            }
            Action::Stop(sound) => {
                if let Some(voice) = self.loops.remove(&sound.file) {
                    graph.stop(voice, now);
                }
                return;
            }
        };
        if let Some(from) = from {
            self.placed.insert(voice, (from, volume));
        }
    }

    fn fade(&mut self, id: u64) {
        if let Some(voice) = self.named.remove(&id) {
            let mut graph = self.graph.lock().unwrap_or_else(PoisonError::into_inner);
            let now = graph.now();
            graph.stop(voice, now);
        }
    }

    /// Moves the listener and the emitters, and with them each sound that plays from one.
    fn place(&mut self, listener: Listener, emitters: &BTreeMap<u64, Point>, seconds: f32) {
        self.scene.place(listener, emitters, seconds);
        let mut graph = self.graph.lock().unwrap_or_else(PoisonError::into_inner);
        self.placed.retain(|voice, _| graph.has(*voice));
        let playing: BTreeSet<u64> = self.placed.values().map(|&(from, _)| from).collect();
        self.scene.release(|id| playing.contains(&id));
        for (&voice, &(from, volume)) in &self.placed {
            if let Some(steer) = self.scene.hear(from) {
                let gain = volume * steer.gain;
                graph.steer(voice, crate::Steer { gain, ..steer });
            }
        }
    }
}

/// Renders the graph for the mixer, a block at a time: a cue waits at most one block, 6 ms.
struct Render {
    graph: Arc<Mutex<Graph>>,
    block: Vec<f32>,
    at: usize,
}

impl Render {
    const FRAMES: usize = 256;

    fn new(graph: Arc<Mutex<Graph>>) -> Self {
        Self {
            graph,
            block: vec![0.0; 2 * Self::FRAMES],
            at: 2 * Self::FRAMES,
        }
    }
}

impl Iterator for Render {
    type Item = f32;

    fn next(&mut self) -> Option<f32> {
        if self.at == self.block.len() {
            let mut graph = self.graph.lock().unwrap_or_else(PoisonError::into_inner);
            graph.render(&mut self.block);
            self.at = 0;
        }
        self.at += 1;
        Some(self.block[self.at - 1])
    }
}

impl Source for Render {
    fn current_span_len(&self) -> Option<usize> {
        None
    }

    fn channels(&self) -> NonZero<u16> {
        NonZero::new(2).expect("not 0")
    }

    fn sample_rate(&self) -> NonZero<u32> {
        NonZero::new(RATE).expect("not 0")
    }

    fn total_duration(&self) -> Option<Duration> {
        None
    }
}

/// Mono at [`RATE`]: the channels of a frame are averaged.
fn decode(bytes: &'static [u8]) -> Result<Clip, String> {
    let decoder = Decoder::try_from(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (channels, rate) = (decoder.channels(), decoder.sample_rate());
    let samples: Vec<f32> = decoder.collect();
    let width = usize::from(channels.get());
    let mono: Vec<f32> = samples
        .chunks_exact(width)
        .map(|frame| frame.iter().sum::<f32>() / width as f32)
        .collect();
    if rate.get() == RATE {
        return Ok(mono.into());
    }
    let buffer = SamplesBuffer::new(NonZero::<u16>::MIN, rate, mono);
    let target = NonZero::new(RATE).expect("not 0");
    Ok(
        UniformSourceIterator::new(buffer, NonZero::<u16>::MIN, target)
            .collect::<Vec<f32>>()
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::space::Curve;
    use crate::{Audio, Cue, Kind, Sound};

    const SOUNDS: &str = include_str!("../tests/fixture/sounds.toml");

    fn sounds() -> Sounds {
        Sounds::new(SOUNDS).unwrap()
    }
    use rodio::mixer::{MixerSource, mixer};

    /// A bare mixer is an output without a card: the test hears what it plays.
    impl Output for Mixer {
        fn mixer(&self) -> &Mixer {
            self
        }
    }

    fn open(files: &Files) -> (Audio, MixerSource) {
        let (mixer, output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let audio = Audio::open_on(Ok(Box::new(mixer)), sounds(), files).unwrap();
        (audio, output)
    }

    fn sound(file: &str) -> Sound {
        sounds().iter().find(|s| s.file == file).unwrap().clone()
    }

    fn heard(output: &mut MixerSource, seconds: f32) -> Vec<f32> {
        output.take((seconds * RATE as f32) as usize).collect()
    }

    fn loud(samples: &[f32]) -> bool {
        samples.iter().any(|s| s.abs() > 0.01)
    }

    /// A mono WAV of 16 bits, as a sound file would be.
    fn wav(samples: &[i16]) -> &'static [u8] {
        wav_of(1, RATE, samples)
    }

    /// A WAV of 16 bits, with `channels` samples a frame.
    fn wav_of(channels: u16, rate: u32, samples: &[i16]) -> &'static [u8] {
        let data = u32::try_from(samples.len() * 2).unwrap();
        let mut bytes = vec![];
        for part in [
            &b"RIFF"[..],
            &(36 + data).to_le_bytes(),
            b"WAVEfmt ",
            &16_u32.to_le_bytes(),
            &1_u16.to_le_bytes(),
            &channels.to_le_bytes(),
            &rate.to_le_bytes(),
            &(rate * 2 * u32::from(channels)).to_le_bytes(),
            &(2 * channels).to_le_bytes(),
            &16_u16.to_le_bytes(),
            b"data",
            &data.to_le_bytes(),
        ] {
            bytes.extend_from_slice(part);
        }
        bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        bytes.leak()
    }

    #[test]
    fn a_file_plays_instead_of_its_placeholder_and_a_broken_one_is_a_problem() {
        let hit = sound("hit.wav");
        let tone: Vec<i16> = (0..RATE / 10)
            .map(|i| if i % 2 == 0 { 20_000 } else { -20_000 })
            .collect();
        let files = [("hit.wav", wav(&tone)), ("strike.wav", &b"not a wav"[..])];
        let (mixer, mut output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let (mut mix, problems) = Mix::new(mixer, &sounds(), &files);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("strike.wav: "), "{problems:?}");
        assert_eq!(mix.clips[&hit.file].len(), tone.len());

        mix.act(&Action::Play(hit), None, None);
        assert!(loud(&heard(&mut output, 0.1)));
        // The file lasts a tenth of a second. Its placeholder would last 0.4.
        assert!(!loud(&heard(&mut output, 0.2)));
    }

    #[test]
    fn a_file_in_stereo_at_another_rate_becomes_mono_at_the_rate_of_the_graph() {
        // Left and right differ: the mono sample is their mean.
        let frames: Vec<i16> = (0..RATE / 20).flat_map(|_| [16_384, 0]).collect();
        let clip = decode(wav_of(2, RATE / 2, &frames)).unwrap();
        // Twice the frames, give or take the last, which the resampler has nothing after.
        assert!(clip.len().abs_diff(frames.len()) <= 2, "{}", clip.len());
        assert!(
            clip.iter().all(|s| (s - 0.25).abs() < 1e-3),
            "{:?}",
            &clip[..4]
        );
        let same = decode(wav_of(2, RATE, &frames)).unwrap();
        assert_eq!(same.len(), frames.len() / 2);
        assert!(same.iter().all(|s| *s == 0.25));
    }

    #[test]
    fn a_loop_plays_until_it_stops() {
        let burn = sound("burn.wav");
        let (mixer, mut output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let (mut mix, problems) = Mix::new(mixer, &sounds(), &[]);
        assert!(problems.is_empty());
        let length = synthesize(burn.placeholder).len() as f32 / RATE as f32;

        mix.act(&Action::Start(burn.clone()), None, None);
        // Again: one drone still, the new one in place of the old.
        mix.act(&Action::Start(burn.clone()), None, None);
        assert_eq!(mix.loops.len(), 1);
        heard(&mut output, length);
        assert!(loud(&heard(&mut output, 0.5)), "it loops");

        mix.act(&Action::Stop(burn.clone()), None, None);
        assert!(mix.loops.is_empty());
        // A player sees a stop at its next look, a few milliseconds later.
        heard(&mut output, 0.05);
        assert!(!loud(&heard(&mut output, 0.5)));
        // Stopping what doesn't play changes nothing.
        mix.act(&Action::Stop(burn.clone()), None, None);
    }

    #[test]
    fn audio_plays_cues_on_its_output() {
        let (mut audio, mut output) = open(&[]);
        assert!(audio.problems().is_empty());
        assert!(!loud(&heard(&mut output, 0.1)), "quiet until a cue");

        audio.hear(&Cue::new(
            "GameplayCue.Unit.Damage",
            "GE_Damage",
            Kind::Execute,
        ));
        assert!(loud(&heard(&mut output, 0.1)), "a hit");
        heard(&mut output, 0.5);
        assert!(!loud(&heard(&mut output, 0.5)), "only once");

        let burn = Cue::new("GameplayCue.Unit.Burn", "", Kind::Add);
        audio.hear(&burn);
        heard(&mut output, 3.0);
        assert!(loud(&heard(&mut output, 0.5)), "the drone loops");

        audio.quiet();
        heard(&mut output, 0.05);
        assert!(!loud(&heard(&mut output, 0.5)), "quiet stops the loop");
        // A cue that has no sound reaches no player.
        audio.hear(&Cue::new("GameplayCue.Nothing", "X", Kind::Execute));
        assert!(!loud(&heard(&mut output, 0.1)));
    }

    /// Two channels, so a test hears left and right apart.
    fn open_stereo(files: &Files) -> (Audio, MixerSource) {
        let (mixer, output) = mixer(NonZero::new(2).unwrap(), NonZero::new(RATE).unwrap());
        let audio = Audio::open_on(Ok(Box::new(mixer)), sounds(), files).unwrap();
        (audio, output)
    }

    /// The energy of the left channel and of the right, over `seconds`.
    fn energies(output: &mut MixerSource, seconds: f32) -> (f32, f32) {
        let samples = heard(output, seconds * 2.0);
        let (frames, _) = samples.as_chunks::<2>();
        let sum = |side: usize| frames.iter().map(|f| f[side] * f[side]).sum::<f32>();
        (sum(0), sum(1))
    }

    /// A sound fades out by its name while the others go on, and the names of those that are over are
    /// forgotten.
    #[test]
    fn a_named_sound_fades_out() {
        let steady = wav(&[8_000; RATE as usize / 2]);
        let (mixer, mut output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let (mut mix, _) = Mix::new(mixer, &sounds(), &[("hit.wav", steady)]);
        let hit = Action::Play(sound("hit.wav"));
        mix.act(&hit, None, Some(1));
        mix.act(&hit, None, Some(2));
        let both = heard(&mut output, 0.1).pop().unwrap();
        mix.fade(1);
        let fading = heard(&mut output, 0.1);
        let one = *fading.last().unwrap();
        assert!((one - both / 2.0).abs() < 1e-3, "{one} of {both}");
        // No step that would click.
        let step = |pair: &[f32]| (pair[0] - pair[1]).abs();
        let most = fading.windows(2).map(step).fold(0.0, f32::max);
        assert!(most < both / 100.0, "{most}");
        // One that is over, or that nobody named, changes nothing.
        mix.fade(1);
        mix.fade(3);
        assert!(loud(&heard(&mut output, 0.1)));
        heard(&mut output, 0.5);
        for id in 4..40 {
            mix.act(&hit, None, Some(id));
            heard(&mut output, 0.6);
            assert!(mix.named.len() <= 2, "{}", mix.named.len());
        }
    }

    #[test]
    fn audio_fades_a_cue_that_it_heard_by_name() {
        let steady = wav(&[8_000; RATE as usize]);
        let (mut audio, mut output) = open(&[("hit.wav", steady)]);
        audio.hear_as(
            &Cue::new("GameplayCue.Unit.Damage", "GE_Damage", Kind::Execute),
            9,
        );
        assert!(loud(&heard(&mut output, 0.1)));
        audio.fade(9);
        heard(&mut output, 0.1);
        assert!(!loud(&heard(&mut output, 0.5)));
        // Without a device there is nothing to fade.
        Audio::silent(sounds()).fade(9);
    }

    const UNIT: u64 = 7;

    /// A strike that lasts two seconds at a steady level, and the audio that hears it, once
    /// the scene knows the unit at `unit` and the listener at `listener`, looking at `target`.
    fn strike(unit: Point, listener: Point, target: Point, space: Space) -> (Audio, MixerSource) {
        let tone: Vec<i16> = (0..2 * RATE)
            .map(|i| if i % 2 == 0 { 8_000 } else { -8_000 })
            .collect();
        let (audio, output) = open_stereo(&[("strike.wav", wav(&tone))]);
        let mut audio = audio.with_space(space);
        assert!(audio.problems().is_empty());
        let units = BTreeMap::from([(UNIT, unit)]);
        audio.place(Listener::looking(listener, target), &units, 0.0);
        let cue = Cue::new("GameplayCue.Unit.Damage", "", Kind::Execute);
        audio.hear(&cue.from(UNIT));
        (audio, output)
    }

    #[test]
    fn the_level_of_a_unit_falls_along_the_curve_as_the_listener_walks_away() {
        let curve = Curve::Inverse {
            near: 2.0,
            far: 40.0,
        };
        let space = Space {
            curve,
            ..Space::default()
        };
        let unit = [3.0, 0.0, -1.0];
        let (mut audio, mut output) = strike(unit, [3.0, 0.0, 0.0], unit, space);
        let units = BTreeMap::from([(UNIT, unit)]);
        let mut levels = vec![];
        for distance in [1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0] {
            // Straight back from the unit, looking at it: in the middle.
            let listener = [unit[0], 0.0, unit[2] + distance];
            audio.place(Listener::looking(listener, unit), &units, 0.0);
            // Past what the mixer had rendered before, and the glide.
            heard(&mut output, 0.1);
            let (left, right) = energies(&mut output, 0.05);
            assert!((left - right).abs() <= left * 1e-4, "{left} {right}");
            levels.push((distance, (left + right).sqrt()));
        }
        let (_, first) = levels[0];
        for (distance, level) in levels {
            let expected = curve.gain(distance) / curve.gain(1.0);
            let ratio = level / first;
            assert!(
                (ratio - expected).abs() < 0.01 * expected,
                "{ratio} at {distance}, not {expected}"
            );
        }
        // At 4 it is half as loud as at 2, and no quieter after `far`.
        assert!((curve.gain(4.0) - 0.5).abs() < 1e-6);
        assert_eq!(curve.gain(64.0), curve.gain(40.0));
    }

    #[test]
    fn the_left_and_right_of_a_unit_follow_the_pan_law_as_the_listener_crosses() {
        let unit = [0.0, 1.0, -10.0];
        let space = Space::default();
        let (mut audio, mut output) = strike(unit, [6.0, 1.0, 0.0], [6.0, 1.0, -10.0], space);
        let units = BTreeMap::from([(UNIT, unit)]);
        let mut before = f32::INFINITY;
        for x in [6.0, 4.0, 2.0, 0.0, -2.0, -4.0, -6.0] {
            // From the right to the left, looking ahead, as a camera that slides.
            let listener = [x, 1.0, 0.0];
            audio.place(Listener::looking(listener, [x, 1.0, -10.0]), &units, 0.0);
            heard(&mut output, 0.1);
            let (left, right) = energies(&mut output, 0.05);
            // The unit is at the left while the listener is at the right.
            let position = (unit[0] - x) / (100.0 + (unit[0] - x) * (unit[0] - x)).sqrt();
            let (l, r) = crate::dsp::pan(position);
            let expected = (l * l) / (r * r);
            let ratio = left / right;
            assert!(
                (ratio - expected).abs() < 0.01 * expected,
                "{ratio} at x {x}, not {expected}"
            );
            assert!(
                ratio < before,
                "more to the right as the listener goes left"
            );
            before = ratio;
        }
    }

    #[test]
    fn a_unit_that_comes_closer_sounds_higher_and_one_that_goes_lower() {
        let space = Space::default();
        let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
        let mut scene = Scene::new(space);
        scene.place(listener, &BTreeMap::from([(UNIT, [0.0, 0.0, -20.0])]), 0.0);
        assert_eq!(scene.hear(UNIT).unwrap().pitch, 1.0, "no velocity yet");
        // 10 units a second towards the listener, for a second: the velocity follows at once.
        scene.place(listener, &BTreeMap::from([(UNIT, [0.0, 0.0, -10.0])]), 1.0);
        let closer = scene.hear(UNIT).unwrap().pitch;
        assert!((closer - 343.0 / 333.0).abs() < 1e-6, "{closer}");
        scene.place(listener, &BTreeMap::from([(UNIT, [0.0, 0.0, -20.0])]), 1.0);
        let away = scene.hear(UNIT).unwrap().pitch;
        assert!((away - 343.0 / 353.0).abs() < 1e-6, "{away}");
        assert_eq!(scene.hear(UNIT + 1), None, "an emitter it doesn't know");
    }

    #[test]
    fn a_loop_two_hold_stays_where_it_is_when_one_of_them_goes() {
        let tone: Vec<i16> = (0..2 * RATE)
            .map(|i| if i % 2 == 0 { 2_000 } else { -2_000 })
            .collect();
        let (audio, mut output) = open_stereo(&[("burn.wav", wav(&tone))]);
        let curve = Curve::Inverse {
            near: 2.0,
            far: 40.0,
        };
        let mut audio = audio.with_space(Space {
            curve,
            ..Space::default()
        });
        let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
        let (first, second) = (UNIT, UNIT + 1);
        let near = BTreeMap::from([(first, [0.0, 0.0, -1.0]), (second, [0.0, 0.0, -1.0])]);
        audio.place(listener, &near, 0.0);
        let burn = |kind, from| Cue::new("GameplayCue.Unit.Burn", "", kind).from(from);
        audio.hear(&burn(Kind::Add, first));
        audio.hear(&burn(Kind::Add, second));
        heard(&mut output, 0.2);
        let (left, right) = energies(&mut output, 0.1);
        let before = left + right;
        assert!(before > 0.0);
        // The first walks out of the burn and far away. The second still burns.
        audio.hear(&burn(Kind::Remove, first));
        let apart = BTreeMap::from([(first, [0.0, 0.0, -40.0]), (second, [0.0, 0.0, -1.0])]);
        audio.place(listener, &apart, 0.0);
        heard(&mut output, 0.1);
        let (left, right) = energies(&mut output, 0.1);
        let after = left + right;
        assert!(
            (after - before).abs() < 0.01 * before,
            "{after}, not {before}"
        );
    }

    #[test]
    fn an_emitter_that_left_is_forgotten_once_its_sound_ends() {
        let tone: Vec<i16> = (0..RATE / 10)
            .map(|i| if i % 2 == 0 { 8_000 } else { -8_000 })
            .collect();
        let (audio, mut output) = open_stereo(&[("strike.wav", wav(&tone))]);
        let mut audio = audio;
        let listener = Listener::looking([0.0; 3], [0.0, 0.0, -1.0]);
        let (unit, quiet) = (UNIT, UNIT + 1);
        let both = BTreeMap::from([(unit, [0.0, 0.0, -5.0]), (quiet, [3.0, 0.0, -5.0])]);
        audio.place(listener, &both, 0.0);
        let cue = Cue::new("GameplayCue.Unit.Damage", "", Kind::Execute);
        audio.hear(&cue.from(unit));
        let scene = |audio: &Audio| audio.device.as_ref().unwrap().mix.scene.clone();
        // Both despawn. The one without a sound goes at once, the unit's strike still plays.
        audio.place(listener, &BTreeMap::new(), 0.0);
        assert_eq!(scene(&audio).hear(quiet), None);
        assert!(scene(&audio).hear(unit).is_some());
        // Once the strike is over, the unit goes too.
        heard(&mut output, 0.5);
        audio.place(listener, &BTreeMap::new(), 0.0);
        assert_eq!(scene(&audio).hear(unit), None);
    }

    #[test]
    fn audio_names_a_file_that_doesnt_decode() {
        let (audio, _output) = open(&[("strike.wav", &b"not a wav"[..])]);
        assert_eq!(audio.problems().len(), 1, "{:?}", audio.problems());
        assert!(audio.problems()[0].starts_with("strike.wav: "));
    }

    #[test]
    fn audio_without_an_output_gives_its_error() {
        let error = Audio::open_on(Err("no sound: none here".into()), sounds(), &[]).err();
        assert_eq!(error.as_deref(), Some("no sound: none here"));
    }

    #[test]
    fn audio_can_move_to_another_thread() {
        fn send<T: Send>() {}
        send::<Audio>();
    }
}
