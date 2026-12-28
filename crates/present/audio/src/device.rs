//! A device, through rodio.

use crate::{Action, Files, RATE, SOUNDS, Sound, synthesize};
use rodio::{Decoder, MixerDeviceSink, Player, Source, buffer::SamplesBuffer};
use std::{collections::BTreeMap, io::Cursor, num::NonZero};

pub(crate) struct Device {
    sink: MixerDeviceSink,
    /// By file name, decoded once.
    clips: BTreeMap<&'static str, SamplesBuffer>,
    loops: BTreeMap<&'static str, Player>,
}

impl Device {
    pub(crate) fn open(files: &Files) -> Result<(Self, Vec<String>), String> {
        let mut sink =
            rodio::DeviceSinkBuilder::open_default_sink().map_err(|e| format!("no sound: {e}"))?;
        // It would print to the terminal when the player ends.
        sink.log_on_drop(false);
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
        let device = Self {
            sink,
            clips,
            loops: BTreeMap::new(),
        };
        Ok((device, problems))
    }

    pub(crate) fn act(&mut self, action: Action) {
        match action {
            Action::Play(sound) => {
                let clip = self.clips[sound.file].clone();
                self.sink.mixer().add(clip.amplify(sound.volume));
            }
            Action::Start(sound) => {
                let player = Player::connect_new(self.sink.mixer());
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
