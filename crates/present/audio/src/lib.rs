//! Plays the sounds of gameplay cues. See docs/decisions/0003-sound.md.
//!
//! The game tells a [`Cue`] for each cue event that UGAS sends, and [`Audio::hear`] plays the sound
//! that the project's [`Sounds`] give for it. A cue that comes and goes, such as a burn that lasts, loops its
//! sound until the last one that holds it is gone. Nothing here reads or writes state: a game sounds
//! the same with or without a device, and its hashes don't know about it.
//!
//! A sound without its file yet plays a placeholder made in code, see [`Placeholder`]. Each plays
//! through a [`Graph`] made of the blocks in [`dsp`], the same natively and as wasm.
//!
//! A cue [`from`](Cue::from) something, such as a unit, is heard from where that is: the game
//! tells [`Audio::place`] where the listener and each emitter are each frame, and [`space`] gives
//! the level, the pan and the Doppler shift of each sound that plays from one.
//!
//! ```
//! use kepler_audio::{Audio, Cue, Kind, Sounds};
//!
//! let sounds = Sounds::new(r#"
//!     [[sound]]
//!     tag = "GameplayCue.Unit.Damage"
//!     file = "hit.wav"
//!     placeholder = "knock"
//! "#).unwrap();
//! // Without a device, as in a test. `Audio::open` takes the default one.
//! let mut audio = Audio::silent(sounds);
//! audio.hear(&Cue::new("GameplayCue.Unit.Damage", "GE_Damage", Kind::Execute));
//! ```

pub mod dsp;
mod graph;
mod sounds;
pub mod space;
mod synth;
mod voices;

mod device;

pub use graph::{BusId, Clip, Graph, MASTER, Play, Steer, VoiceId};
pub use sounds::{Placeholder, Sound, Sounds};
pub use synth::{RATE, synthesize};
pub use voices::{Action, Voices};

use std::collections::BTreeMap;

/// What a cue does, as UGAS says (§12).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Once, such as a hit.
    Execute,
    /// It begins, and lasts until a [`Kind::Remove`].
    Add,
    Remove,
}

/// A cue event, with the names of its tag and its effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub tag: String,
    pub effect: String,
    pub kind: Kind,
    /// What it sounds from, such as an entity: see [`Audio::place`]. `None` sounds from the
    /// listener.
    pub from: Option<u64>,
}

impl Cue {
    #[must_use]
    pub fn new(tag: &str, effect: &str, kind: Kind) -> Self {
        Self {
            tag: tag.to_owned(),
            effect: effect.to_owned(),
            kind,
            from: None,
        }
    }

    /// The same cue, heard from the emitter `from`.
    #[must_use]
    pub fn from(self, from: u64) -> Self {
        Self {
            from: Some(from),
            ..self
        }
    }
}

/// The real sound files, by the names in [`Sounds`]. WAV for now.
pub type Files = [(&'static str, &'static [u8])];

/// Plays cues on a device, or on none.
pub struct Audio {
    voices: Voices,
    device: Option<device::Device>,
    problems: Vec<String>,
}

impl Audio {
    /// Hears cues and plays nothing.
    #[must_use]
    pub fn silent(sounds: Sounds) -> Self {
        Self {
            voices: Voices::new(sounds),
            device: None,
            problems: vec![],
        }
    }

    /// Plays on the default device. A file in `files` that doesn't decode gives its placeholder
    /// instead, and a [`problem`](Self::problems).
    ///
    /// # Errors
    /// If there is no device.
    pub fn open(sounds: Sounds, files: &Files) -> Result<Self, String> {
        Self::open_on(device::default_output(), sounds, files)
    }

    /// Hears the world with these distances, speed of sound and Doppler, and not with
    /// [`Space::default`](space::Space::default).
    #[must_use]
    pub fn with_space(mut self, space: space::Space) -> Self {
        if let Some(device) = &mut self.device {
            device.set_space(space);
        }
        self
    }

    /// Plays on `output`, or gives its error. A test passes a mixer of its own here.
    fn open_on(
        output: Result<Box<dyn device::Output>, String>,
        sounds: Sounds,
        files: &Files,
    ) -> Result<Self, String> {
        let (device, problems) = device::Device::new(output?, &sounds, files);
        Ok(Self {
            device: Some(device),
            problems,
            ..Self::silent(sounds)
        })
    }

    /// The project's sounds, as [`Audio::open`] or [`Audio::silent`] got them.
    #[must_use]
    pub fn sounds(&self) -> &Sounds {
        self.voices.sounds()
    }

    /// Why a sound plays its placeholder instead of its file.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Plays the sound of a cue, starts its loop or stops it.
    pub fn hear(&mut self, cue: &Cue) {
        self.play(cue, None);
    }

    /// As [`hear`](Self::hear), with a number of the caller's that names the sound that plays once,
    /// to [`fade`](Self::fade) it.
    pub fn hear_as(&mut self, cue: &Cue, id: u64) {
        self.play(cue, Some(id));
    }

    fn play(&mut self, cue: &Cue, id: Option<u64>) {
        let Some(action) = self.voices.cue(cue) else {
            return;
        };
        if let Some(device) = &mut self.device {
            device.act(&action, cue.from, id);
        }
    }

    /// Fades out the sound that [`hear_as`](Self::hear_as) named `id`, if it still plays, such as
    /// one of something that never happened after all. A loop ends with the `Remove` of its cue.
    pub fn fade(&mut self, id: u64) {
        if let Some(device) = &mut self.device {
            device.fade(id);
        }
    }

    /// Where the listener and the emitters are now, `seconds` after the last time, by the numbers
    /// that [`Cue::from`] names. Each sound that plays from one follows it.
    pub fn place(
        &mut self,
        listener: space::Listener,
        emitters: &BTreeMap<u64, space::Point>,
        seconds: f32,
    ) {
        if let Some(device) = &mut self.device {
            device.place(listener, emitters, seconds);
        }
    }

    /// Stops every loop, such as when the game starts again.
    pub fn quiet(&mut self) {
        for action in self.voices.clear() {
            if let Some(device) = &mut self.device {
                device.act(&action, None, None);
            }
        }
        if let Some(device) = &mut self.device {
            device.forget();
        }
    }
}
