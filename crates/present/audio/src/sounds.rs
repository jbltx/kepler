//! Which sound each cue plays: the project's `sounds.toml`. The engine ships no entries.
//!
//! ```toml
//! # An entry for one effect comes before the one for any effect with its tag.
//! [[sound]]
//! tag = "GameplayCue.Unit.Damage"
//! effect = "GE_Damage"      # Only for this effect. Leave it out for any effect.
//! file = "hit.wav"          # The real sound. Until it is there, the placeholder plays.
//! placeholder = "noise"     # noise, drone or knock.
//! looping = false           # Plays from Add to Remove. Default false.
//! volume = 1.0              # A gain: above 1 makes a quiet file louder. Default 1.
//! ```

use serde::Deserialize;

/// Made in code, until the real file is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Placeholder {
    /// A short burst of noise that dies away.
    Noise,
    /// A low hum, two seconds that loop without a seam.
    Drone,
    /// A short low knock.
    Knock,
}

/// The sound of a cue.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sound {
    /// The tag of the cue, such as `GameplayCue.Unit.Damage`.
    pub tag: String,
    /// Only for this effect. `None` for any effect with the tag.
    #[serde(default)]
    pub effect: Option<String>,
    /// The real sound, a WAV file, once there is one. Until then it plays the placeholder.
    pub file: String,
    pub placeholder: Placeholder,
    /// Whether it plays from [`Kind::Add`](crate::Kind::Add) to [`Kind::Remove`](crate::Kind::Remove).
    #[serde(default)]
    pub looping: bool,
    /// A gain: 1 plays the file as it is. Above 1 makes a quiet file louder.
    #[serde(default = "one")]
    pub volume: f32,
}

fn one() -> f32 {
    1.0
}

/// Louder than four times would clip all but the quietest file.
const LOUDEST: f32 = 4.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    sound: Vec<Sound>,
}

/// The sounds of a project, in the order of its `sounds.toml`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sounds(Vec<Sound>);

impl Sounds {
    /// Reads a `sounds.toml`.
    ///
    /// # Errors
    /// If it doesn't parse, two sounds share a file, two entries share a tag and an effect (or a
    /// tag and no effect), a volume isn't in (0, 4], or an entry for one effect comes after the one
    /// for any effect with its tag. [`Sounds::get`] picks the first, so the other would never play.
    pub fn new(text: &str) -> Result<Self, String> {
        let file: File = toml::from_str(text).map_err(|e| format!("sounds.toml: {e}"))?;
        let sounds = file.sound;
        for (at, sound) in sounds.iter().enumerate() {
            let fail = |why: &str| Err(format!("sounds.toml: {}: {why}", sound.file));
            if sounds[..at].iter().any(|s| s.file == sound.file) {
                return fail("another sound has this file");
            }
            if sounds[..at]
                .iter()
                .any(|s| s.tag == sound.tag && s.effect == sound.effect)
            {
                return fail("another entry has its tag and effect, and comes first");
            }
            if !(sound.volume > 0.0 && sound.volume <= LOUDEST) {
                return fail("its volume isn't above 0 and at most 4");
            }
            let hidden = sounds[..at]
                .iter()
                .any(|s| s.tag == sound.tag && s.effect.is_none());
            if sound.effect.is_some() && hidden {
                return fail("an entry for any effect with its tag comes first and hides it");
            }
        }
        Ok(Self(sounds))
    }

    /// The sound of a cue with this tag from this effect, if it has one.
    #[must_use]
    pub fn get(&self, tag: &str, effect: &str) -> Option<&Sound> {
        let of_tag = || self.0.iter().filter(move |s| s.tag == tag);
        of_tag()
            .find(|s| s.effect.as_deref() == Some(effect))
            .or_else(|| of_tag().find(|s| s.effect.is_none()))
    }

    /// Whether the sound of this cue loops.
    #[must_use]
    pub fn loops(&self, tag: &str, effect: &str) -> bool {
        self.get(tag, effect).is_some_and(|s| s.looping)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Sound> {
        self.0.iter()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
