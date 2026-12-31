//! A device, through rodio.

use crate::dsp::Envelope;
use crate::{Action, Clip, Files, Graph, Play, RATE, Sounds, VoiceId, synthesize};
use rodio::source::UniformSourceIterator;
use rodio::{Decoder, MixerDeviceSink, Source, buffer::SamplesBuffer, mixer::Mixer};
use std::collections::BTreeMap;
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

    pub(crate) fn act(&mut self, action: &Action) {
        self.mix.act(action);
    }
}

/// What plays, on any mixer: a [`Graph`] that one source on the mixer renders. Apart from the
/// device, so that a test hears it on a machine without one, such as CI.
struct Mix {
    graph: Arc<Mutex<Graph>>,
    /// By file name, decoded once.
    clips: BTreeMap<String, Clip>,
    loops: BTreeMap<String, VoiceId>,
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
        };
        (mix, problems)
    }

    fn act(&mut self, action: &Action) {
        let mut graph = self.graph.lock().unwrap_or_else(PoisonError::into_inner);
        let now = graph.now();
        match action {
            Action::Play(sound) => {
                let play = Play {
                    gain: sound.volume,
                    ..Play::default()
                };
                graph.play(Arc::clone(&self.clips[&sound.file]), play, now);
            }
            Action::Start(sound) => {
                let play = Play {
                    gain: sound.volume,
                    looping: true,
                    envelope: Some(LOOP),
                    ..Play::default()
                };
                let voice = graph.play(Arc::clone(&self.clips[&sound.file]), play, now);
                if let Some(old) = self.loops.insert(sound.file.clone(), voice) {
                    graph.stop(old, now);
                }
            }
            Action::Stop(sound) => {
                if let Some(voice) = self.loops.remove(&sound.file) {
                    graph.stop(voice, now);
                }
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

        mix.act(&Action::Play(hit));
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

        mix.act(&Action::Start(burn.clone()));
        // Again: one drone still, the new one in place of the old.
        mix.act(&Action::Start(burn.clone()));
        assert_eq!(mix.loops.len(), 1);
        heard(&mut output, length);
        assert!(loud(&heard(&mut output, 0.5)), "it loops");

        mix.act(&Action::Stop(burn.clone()));
        assert!(mix.loops.is_empty());
        // A player sees a stop at its next look, a few milliseconds later.
        heard(&mut output, 0.05);
        assert!(!loud(&heard(&mut output, 0.5)));
        // Stopping what doesn't play changes nothing.
        mix.act(&Action::Stop(burn.clone()));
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
