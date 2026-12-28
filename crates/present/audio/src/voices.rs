//! What to do with each cue, without a device.

use crate::{Cue, Kind, Sound, sound_for};
use std::collections::BTreeMap;

/// What a device does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Once.
    Play(&'static Sound),
    /// Loops until a [`Action::Stop`].
    Start(&'static Sound),
    Stop(&'static Sound),
}

/// Counts who holds each loop. Two in the lava are one rumble, which ends when both are out.
#[derive(Default)]
pub struct Voices {
    holds: BTreeMap<&'static str, (u32, &'static Sound)>,
}

impl Voices {
    /// What to do for this cue. `None` for a cue without a sound, or one that changes nothing that
    /// can be heard.
    pub fn cue(&mut self, cue: &Cue) -> Option<Action> {
        let sound = sound_for(&cue.tag, &cue.effect)?;
        if !sound.looping {
            // A sound that doesn't loop plays when the cue begins, and has no end.
            return matches!(cue.kind, Kind::Execute | Kind::Add).then_some(Action::Play(sound));
        }
        match cue.kind {
            Kind::Execute => None,
            Kind::Add => {
                let (holds, _) = self.holds.entry(sound.file).or_insert((0, sound));
                *holds += 1;
                (*holds == 1).then_some(Action::Start(sound))
            }
            Kind::Remove => {
                let (holds, _) = self.holds.get_mut(sound.file)?;
                *holds -= 1;
                if *holds > 0 {
                    return None;
                }
                self.holds.remove(sound.file);
                Some(Action::Stop(sound))
            }
        }
    }

    /// Stops all loops.
    pub fn clear(&mut self) -> Vec<Action> {
        let holds = std::mem::take(&mut self.holds);
        holds.into_values().map(|(_, s)| Action::Stop(s)).collect()
    }
}
