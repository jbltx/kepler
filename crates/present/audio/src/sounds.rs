//! Which sound each cue plays.

/// Made in code, until the real file is there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placeholder {
    /// A short burst of noise that dies away: fire that hits.
    Burst,
    /// A low rumble, two seconds that loop without a seam: lava.
    Rumble,
    /// A short low knock: a claw that hits.
    Thud,
}

/// The sound of a cue.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    /// The tag of the cue, such as `GameplayCue.Character.Damage`.
    pub tag: &'static str,
    /// Only for this effect. `None` for any effect with the tag.
    pub effect: Option<&'static str>,
    /// The real sound, a WAV file, once there is one. Until then it plays the placeholder.
    pub file: &'static str,
    pub placeholder: Placeholder,
    /// Whether it plays from [`Kind::Add`](crate::Kind::Add) to [`Kind::Remove`](crate::Kind::Remove).
    pub looping: bool,
    /// A gain: 1 plays the file as it is. Above 1 makes a quiet file louder.
    pub volume: f32,
}

/// Each cue that has a sound. An entry for one effect comes before the one for any effect.
///
/// Lava has no cue in its documents yet, so the player tells `GameplayCue.Lava.Burn` while somebody
/// burns. A cue in `lava_burn_effect.yaml` would change the state hashes, so it waits for a PR of
/// its own. For the same reason the player tells `GameplayCue.Fireball.Cast` when the hero starts a
/// cast, and `GameplayCue.Round.Won` or `GameplayCue.Round.Lost` when the round ends.
///
/// Each volume brings its file near -19 LUFS. The loudness of each file, measured with `ffmpeg -af
/// ebur128`, is in its comment.
pub const SOUNDS: [Sound; 6] = [
    Sound {
        tag: "GameplayCue.Character.Damage",
        effect: Some("SimpleDamageEffect"),
        // -19.4 LUFS.
        file: "fireball-impact.wav",
        placeholder: Placeholder::Burst,
        looping: false,
        volume: 1.05,
    },
    Sound {
        tag: "GameplayCue.Character.Damage",
        effect: None,
        // -15.6 LUFS.
        file: "goblin-claw.wav",
        placeholder: Placeholder::Thud,
        looping: false,
        volume: 0.68,
    },
    Sound {
        tag: "GameplayCue.Lava.Burn",
        effect: None,
        // -28.0 LUFS, with its peak at -15.4 dBFS: room for 9 dB.
        file: "lava-loop.wav",
        placeholder: Placeholder::Rumble,
        looping: true,
        volume: 2.8,
    },
    Sound {
        tag: "GameplayCue.Fireball.Cast",
        effect: None,
        // -16.1 LUFS.
        file: "fireball-cast.wav",
        placeholder: Placeholder::Burst,
        looping: false,
        volume: 0.72,
    },
    Sound {
        tag: "GameplayCue.Round.Won",
        effect: None,
        // -21.0 LUFS, with its peak at -5.7 dBFS.
        file: "round-won.wav",
        placeholder: Placeholder::Thud,
        looping: false,
        volume: 1.26,
    },
    Sound {
        tag: "GameplayCue.Round.Lost",
        effect: None,
        // -18.6 LUFS.
        file: "round-lost.wav",
        placeholder: Placeholder::Thud,
        looping: false,
        volume: 0.95,
    },
];

/// The sound of a cue with this tag from this effect, if it has one.
#[must_use]
pub fn sound_for(tag: &str, effect: &str) -> Option<&'static Sound> {
    let of_tag = || SOUNDS.iter().filter(move |s| s.tag == tag);
    of_tag()
        .find(|s| s.effect == Some(effect))
        .or_else(|| of_tag().find(|s| s.effect.is_none()))
}
