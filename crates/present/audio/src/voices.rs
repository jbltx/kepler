//! What to do with each cue, without a device.

use crate::{Cue, Kind, Sound, Sounds};
use std::collections::BTreeMap;

/// What a device does.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Once.
    Play(Sound),
    /// Loops until a [`Action::Stop`].
    Start(Sound),
    Stop(Sound),
}

/// Counts who holds each loop. Two units in a burn are one drone, which ends when both are out.
#[derive(Default)]
pub struct Voices {
    sounds: Sounds,
    /// By file name.
    holds: BTreeMap<String, u32>,
}

impl Voices {
    /// Plays the sounds of this project.
    #[must_use]
    pub fn new(sounds: Sounds) -> Self {
        Self {
            sounds,
            holds: BTreeMap::new(),
        }
    }

    /// The project's sounds.
    #[must_use]
    pub fn sounds(&self) -> &Sounds {
        &self.sounds
    }

    /// What to do for this cue. `None` for a cue without a sound, or one that changes nothing that
    /// can be heard.
    pub fn cue(&mut self, cue: &Cue) -> Option<Action> {
        let sound = self.sounds.get(&cue.tag, &cue.effect)?;
        if !sound.looping {
            // A sound that doesn't loop plays when the cue begins, and has no end.
            return matches!(cue.kind, Kind::Execute | Kind::Add)
                .then(|| Action::Play(sound.clone()));
        }
        match cue.kind {
            Kind::Execute => None,
            Kind::Add => {
                let holds = self.holds.entry(sound.file.clone()).or_insert(0);
                *holds += 1;
                (*holds == 1).then(|| Action::Start(sound.clone()))
            }
            Kind::Remove => {
                let holds = self.holds.get_mut(&sound.file)?;
                *holds -= 1;
                if *holds > 0 {
                    return None;
                }
                self.holds.remove(&sound.file);
                Some(Action::Stop(sound.clone()))
            }
        }
    }

    /// Stops all loops.
    pub fn clear(&mut self) -> Vec<Action> {
        let holds = std::mem::take(&mut self.holds);
        holds
            .into_keys()
            .filter_map(|file| self.sounds.iter().find(|s| s.file == file))
            .map(|s| Action::Stop(s.clone()))
            .collect()
    }
}
