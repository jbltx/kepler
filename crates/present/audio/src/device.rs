//! A device, through rodio.

use crate::{Action, Files, RATE, SOUNDS, Sound, synthesize};
use rodio::{Decoder, MixerDeviceSink, Player, Source, buffer::SamplesBuffer, mixer::Mixer};
use std::{collections::BTreeMap, io::Cursor, num::NonZero};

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
    pub(crate) fn new(output: Box<dyn Output>, files: &Files) -> (Self, Vec<String>) {
        let (mix, problems) = Mix::new(output.mixer().clone(), files);
        let device = Self {
            _output: output,
            mix,
        };
        (device, problems)
    }

    pub(crate) fn act(&mut self, action: Action) {
        self.mix.act(action);
    }
}

/// What plays, on any mixer. Apart from the device, so that a test hears it on a machine without
/// one, such as CI.
struct Mix {
    mixer: Mixer,
    /// By file name, decoded once.
    clips: BTreeMap<&'static str, SamplesBuffer>,
    loops: BTreeMap<&'static str, Player>,
}

impl Mix {
    fn new(mixer: Mixer, files: &Files) -> (Self, Vec<String>) {
        let mut problems = vec![];
        let mut clips = BTreeMap::new();
        for sound in &SOUNDS {
            let file = files.iter().find(|(name, _)| *name == sound.file);
            let clip = match file.map(|(_, bytes)| decode(bytes)) {
                Some(Ok(clip)) => clip,
                Some(Err(e)) => {
                    problems.push(format!("{}: {e}", sound.file));
                    placeholder(sound)
                }
                None => placeholder(sound),
            };
            clips.insert(sound.file, clip);
        }
        let mix = Self {
            mixer,
            clips,
            loops: BTreeMap::new(),
        };
        (mix, problems)
    }

    fn act(&mut self, action: Action) {
        match action {
            Action::Play(sound) => {
                let clip = self.clips[sound.file].clone();
                self.mixer.add(clip.amplify(sound.volume));
            }
            Action::Start(sound) => {
                let player = Player::connect_new(&self.mixer);
                player.set_volume(sound.volume);
                player.append(self.clips[sound.file].clone().repeat_infinite());
                if let Some(old) = self.loops.insert(sound.file, player) {
                    old.stop();
                }
            }
            Action::Stop(sound) => {
                if let Some(player) = self.loops.remove(sound.file) {
                    player.stop();
                }
            }
        }
    }
}

fn placeholder(sound: &Sound) -> SamplesBuffer {
    let rate = NonZero::new(RATE).expect("not 0");
    SamplesBuffer::new(NonZero::<u16>::MIN, rate, synthesize(sound.placeholder))
}

fn decode(bytes: &'static [u8]) -> Result<SamplesBuffer, String> {
    let decoder = Decoder::try_from(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let (channels, rate) = (decoder.channels(), decoder.sample_rate());
    Ok(SamplesBuffer::new(
        channels,
        rate,
        decoder.collect::<Vec<_>>(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Audio, Cue, Kind};
    use rodio::mixer::{MixerSource, mixer};

    /// A bare mixer is an output without a card: the test hears what it plays.
    impl Output for Mixer {
        fn mixer(&self) -> &Mixer {
            self
        }
    }

    fn open(files: &Files) -> (Audio, MixerSource) {
        let (mixer, output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let audio = Audio::open_on(Ok(Box::new(mixer)), files).unwrap();
        (audio, output)
    }

    fn sound(file: &str) -> &'static Sound {
        SOUNDS.iter().find(|s| s.file == file).unwrap()
    }

    fn heard(output: &mut MixerSource, seconds: f32) -> Vec<f32> {
        output.take((seconds * RATE as f32) as usize).collect()
    }

    fn loud(samples: &[f32]) -> bool {
        samples.iter().any(|s| s.abs() > 0.01)
    }

    /// A mono WAV of 16 bits, as a sound file would be.
    fn wav(samples: &[i16]) -> &'static [u8] {
        let data = u32::try_from(samples.len() * 2).unwrap();
        let mut bytes = vec![];
        for part in [
            &b"RIFF"[..],
            &(36 + data).to_le_bytes(),
            b"WAVEfmt ",
            &16_u32.to_le_bytes(),
            &1_u16.to_le_bytes(),
            &1_u16.to_le_bytes(),
            &RATE.to_le_bytes(),
            &(RATE * 2).to_le_bytes(),
            &2_u16.to_le_bytes(),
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
        let hit = sound("fireball-impact.wav");
        let tone: Vec<i16> = (0..RATE / 10)
            .map(|i| if i % 2 == 0 { 20_000 } else { -20_000 })
            .collect();
        let files = [
            (hit.file, wav(&tone)),
            ("goblin-claw.wav", &b"not a wav"[..]),
        ];
        let (mixer, mut output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let (mut mix, problems) = Mix::new(mixer, &files);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(problems[0].starts_with("goblin-claw.wav: "), "{problems:?}");
        assert_eq!(mix.clips[hit.file].len(), tone.len());

        mix.act(Action::Play(hit));
        assert!(loud(&heard(&mut output, 0.1)));
        // The file lasts a tenth of a second. Its placeholder would last 0.4.
        assert!(!loud(&heard(&mut output, 0.2)));
    }

    #[test]
    fn a_loop_plays_until_it_stops() {
        let lava = sound("lava-loop.wav");
        let (mixer, mut output) = mixer(NonZero::<u16>::MIN, NonZero::new(RATE).unwrap());
        let (mut mix, problems) = Mix::new(mixer, &[]);
        assert!(problems.is_empty());
        let length = synthesize(lava.placeholder).len() as f32 / RATE as f32;

        mix.act(Action::Start(lava));
        // Again: one rumble still, the new one in place of the old.
        mix.act(Action::Start(lava));
        assert_eq!(mix.loops.len(), 1);
        heard(&mut output, length);
        assert!(loud(&heard(&mut output, 0.5)), "it loops");

        mix.act(Action::Stop(lava));
        assert!(mix.loops.is_empty());
        // A player sees a stop at its next look, a few milliseconds later.
        heard(&mut output, 0.05);
        assert!(!loud(&heard(&mut output, 0.5)));
        // Stopping what doesn't play changes nothing.
        mix.act(Action::Stop(lava));
    }

    #[test]
    fn audio_plays_cues_on_its_output() {
        let (mut audio, mut output) = open(&[]);
        assert!(audio.problems().is_empty());
        assert!(!loud(&heard(&mut output, 0.1)), "quiet until a cue");

        audio.hear(&Cue::new(
            "GameplayCue.Character.Damage",
            "SimpleDamageEffect",
            Kind::Execute,
        ));
        assert!(loud(&heard(&mut output, 0.1)), "a hit");
        heard(&mut output, 0.5);
        assert!(!loud(&heard(&mut output, 0.5)), "only once");

        let lava = Cue::new("GameplayCue.Lava.Burn", "LavaBurnEffect", Kind::Add);
        audio.hear(&lava);
        heard(&mut output, 3.0);
        assert!(loud(&heard(&mut output, 0.5)), "the rumble loops");

        audio.quiet();
        heard(&mut output, 0.05);
        assert!(!loud(&heard(&mut output, 0.5)), "quiet stops the loop");
        // A cue that has no sound reaches no player.
        audio.hear(&Cue::new("GameplayCue.Nothing", "X", Kind::Execute));
        assert!(!loud(&heard(&mut output, 0.1)));
    }

    #[test]
    fn audio_names_a_file_that_doesnt_decode() {
        let (audio, _output) = open(&[("goblin-claw.wav", &b"not a wav"[..])]);
        assert_eq!(audio.problems().len(), 1, "{:?}", audio.problems());
        assert!(audio.problems()[0].starts_with("goblin-claw.wav: "));
    }

    #[test]
    fn audio_without_an_output_gives_its_error() {
        let error = Audio::open_on(Err("no sound: none here".into()), &[]).err();
        assert_eq!(error.as_deref(), Some("no sound: none here"));
    }

    #[test]
    fn audio_can_move_to_another_thread() {
        fn send<T: Send>() {}
        send::<Audio>();
    }
}
