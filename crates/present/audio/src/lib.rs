//! Plays the sounds of gameplay cues. See docs/decisions/0003-sound.md.
//!
//! The game tells a [`Cue`] for each cue event that UGAS sends, and [`Audio::hear`] plays the sound
//! that [`SOUNDS`] gives for it. A cue that comes and goes, such as standing in lava, loops its
//! sound until the last one that holds it is gone. Nothing here reads or writes state: a game sounds
//! the same with or without a device, and its hashes don't know about it.
//!
//! A sound without its file yet plays a placeholder made in code, see [`Placeholder`].
//!
//! ```
//! use kepler_audio::{Audio, Cue, Kind};
//!
//! // Without a device, as in a test. `Audio::open` takes the default one.
//! let mut audio = Audio::silent();
//! audio.hear(&Cue::new("GameplayCue.Character.Damage", "SimpleDamageEffect", Kind::Execute));
//! ```

mod sounds;
mod synth;
mod voices;

#[cfg(not(target_os = "linux"))]
mod device;

pub use sounds::{Placeholder, SOUNDS, Sound, sound_for};
pub use synth::{RATE, synthesize};
pub use voices::{Action, Voices};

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
}

impl Cue {
    #[must_use]
    pub fn new(tag: &str, effect: &str, kind: Kind) -> Self {
        Self {
            tag: tag.to_owned(),
            effect: effect.to_owned(),
            kind,
        }
    }
}

/// The real sound files, by the names in [`SOUNDS`]. WAV for now.
pub type Files = [(&'static str, &'static [u8])];

/// Plays cues on a device, or on none.
pub struct Audio {
    voices: Voices,
    #[cfg(not(target_os = "linux"))]
    device: Option<device::Device>,
    problems: Vec<String>,
}

impl Audio {
    /// Hears cues and plays nothing.
    #[must_use]
    pub fn silent() -> Self {
        Self {
            voices: Voices::default(),
            #[cfg(not(target_os = "linux"))]
            device: None,
            problems: vec![],
        }
    }

    /// Plays on the default device. A file in `files` that doesn't decode gives its placeholder
    /// instead, and a [`problem`](Self::problems).
    ///
    /// # Errors
    /// If there is no device, or on Linux, where Kepler has no sound yet.
    pub fn open(files: &Files) -> Result<Self, String> {
        #[cfg(not(target_os = "linux"))]
        {
            let (device, problems) = device::Device::open(files)?;
            Ok(Self {
                device: Some(device),
                problems,
                ..Self::silent()
            })
        }
        #[cfg(target_os = "linux")]
        {
            let _ = files;
            Err("Kepler has no sound on Linux yet".into())
        }
    }

    /// Why a sound plays its placeholder instead of its file.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Plays the sound of a cue, starts its loop or stops it.
    pub fn hear(&mut self, cue: &Cue) {
        let Some(action) = self.voices.cue(cue) else {
            return;
        };
        #[cfg(not(target_os = "linux"))]
        if let Some(device) = &mut self.device {
            device.act(action);
        }
        #[cfg(target_os = "linux")]
        let _ = action;
    }

    /// Stops every loop, such as when the game starts again.
    pub fn quiet(&mut self) {
        for action in self.voices.clear() {
            #[cfg(not(target_os = "linux"))]
            if let Some(device) = &mut self.device {
                device.act(action);
            }
            #[cfg(target_os = "linux")]
            let _ = action;
        }
    }
}
