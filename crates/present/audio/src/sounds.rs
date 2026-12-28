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
    /// From 0 to 1.
    pub volume: f32,
}

/// Each cue that has a sound. An entry for one effect comes before the one for any effect.
///
/// Lava has no cue in its documents yet, so the player tells `GameplayCue.Lava.Burn` while somebody
/// burns. A cue in `lava_burn_effect.yaml` would change the state hashes, so it waits for a PR of
/// its own.
pub const SOUNDS: [Sound; 3] = [
    Sound {
        tag: "GameplayCue.Character.Damage",
        effect: Some("SimpleDamageEffect"),
        file: "fireball_hit.wav",
        placeholder: Placeholder::Burst,
        looping: false,
        volume: 0.5,
    },
    Sound {
        tag: "GameplayCue.Character.Damage",
        effect: None,
        file: "claw_hit.wav",
        placeholder: Placeholder::Thud,
        looping: false,
        volume: 0.5,
    },
    Sound {
        tag: "GameplayCue.Lava.Burn",
        effect: None,
        file: "lava_loop.wav",
        placeholder: Placeholder::Rumble,
        looping: true,
        volume: 0.35,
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
