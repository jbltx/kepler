//! Which sound each cue plays, and when.

use kepler_audio::{
    Action, Audio, Cue, Kind, Placeholder, RATE, SOUNDS, Voices, sound_for, synthesize,
};
use std::collections::BTreeSet;

const DAMAGE: &str = "GameplayCue.Character.Damage";
const LAVA: &str = "GameplayCue.Lava.Burn";

fn cue(tag: &str, effect: &str, kind: Kind) -> Cue {
    Cue::new(tag, effect, kind)
}

#[test]
fn fireball_and_lava_have_their_own_sounds() {
    let fireball = sound_for(DAMAGE, "SimpleDamageEffect").unwrap();
    assert_eq!(
        (fireball.file, fireball.placeholder, fireball.looping),
        ("fireball-impact.wav", Placeholder::Burst, false)
    );
    let lava = sound_for(LAVA, "LavaBurnEffect").unwrap();
    assert_eq!(
        (lava.file, lava.placeholder, lava.looping),
        ("lava-loop.wav", Placeholder::Rumble, true)
    );
    // Another effect with the tag of the fireball, such as a claw, sounds different.
    let claw = sound_for(DAMAGE, "GoblinClawEffect").unwrap();
    assert_eq!(claw.file, "goblin-claw.wav");
    assert_eq!(sound_for("GameplayCue.Nothing", "SimpleDamageEffect"), None);
}

#[test]
fn each_sound_has_its_own_file() {
    let files: BTreeSet<_> = SOUNDS.iter().map(|s| s.file).collect();
    assert_eq!(files.len(), SOUNDS.len());
    for sound in &SOUNDS {
        assert!(sound.file.ends_with(".wav"), "{}", sound.file);
        // Louder than four times would clip all but the quietest file.
        assert!(sound.volume > 0.0 && sound.volume <= 4.0, "{}", sound.file);
        // Otherwise the entry for any effect would hide it.
        if sound.effect.is_some() {
            let first = SOUNDS.iter().position(|s| s.tag == sound.tag).unwrap();
            assert_eq!(SOUNDS[first].effect, sound.effect, "{}", sound.file);
        }
    }
}

#[test]
fn a_hit_plays_once() {
    let mut voices = Voices::default();
    let fireball = sound_for(DAMAGE, "SimpleDamageEffect").unwrap();
    let hit = cue(DAMAGE, "SimpleDamageEffect", Kind::Execute);
    assert_eq!(voices.cue(&hit), Some(Action::Play(fireball)));
    assert_eq!(voices.cue(&hit), Some(Action::Play(fireball)));
    let end = cue(DAMAGE, "SimpleDamageEffect", Kind::Remove);
    assert_eq!(voices.cue(&end), None);
    assert_eq!(
        voices.cue(&cue("GameplayCue.Nothing", "X", Kind::Execute)),
        None
    );
}

#[test]
fn lava_rumbles_while_anybody_burns() {
    let mut voices = Voices::default();
    let lava = sound_for(LAVA, "LavaBurnEffect").unwrap();
    let [add, remove, tick] =
        [Kind::Add, Kind::Remove, Kind::Execute].map(|kind| cue(LAVA, "LavaBurnEffect", kind));
    // Out before in changes nothing.
    assert_eq!(voices.cue(&remove), None);
    assert_eq!(voices.cue(&add), Some(Action::Start(lava)));
    // A second one in the lava, and a burn each second.
    assert_eq!(voices.cue(&add), None);
    assert_eq!(voices.cue(&tick), None);
    assert_eq!(voices.cue(&remove), None);
    assert_eq!(voices.cue(&remove), Some(Action::Stop(lava)));
    assert_eq!(voices.cue(&remove), None);

    assert_eq!(voices.cue(&add), Some(Action::Start(lava)));
    assert_eq!(voices.clear(), [Action::Stop(lava)]);
    assert_eq!(voices.clear(), []);
    assert_eq!(voices.cue(&add), Some(Action::Start(lava)));
}

#[test]
fn placeholders_are_short_loud_enough_and_the_same_each_time() {
    for (placeholder, seconds) in [
        (Placeholder::Burst, 0.4),
        (Placeholder::Rumble, 2.0),
        (Placeholder::Thud, 0.18),
    ] {
        let samples = synthesize(placeholder);
        assert_eq!(samples, synthesize(placeholder));
        let length = samples.len() as f32 / RATE as f32;
        assert!((length - seconds).abs() < 0.01, "{placeholder:?}: {length}");
        let peak = samples.iter().fold(0.0_f32, |m, s| m.max(s.abs()));
        assert!((0.05..=1.0).contains(&peak), "{placeholder:?}: {peak}");
        assert!(samples.iter().all(|s| s.is_finite()));
    }
}

#[test]
fn the_rumble_loops_without_a_click() {
    let rumble = synthesize(Placeholder::Rumble);
    let step = |a: f32, b: f32| (a - b).abs();
    let biggest = rumble
        .windows(2)
        .map(|w| step(w[0], w[1]))
        .fold(0.0, f32::max);
    let seam = step(rumble[rumble.len() - 1], rumble[0]);
    assert!(
        seam <= biggest * 1.5,
        "{seam} at the seam, {biggest} elsewhere"
    );
}

#[test]
fn a_burst_dies_away() {
    let burst = synthesize(Placeholder::Burst);
    let loudness = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
    let quarter = burst.len() / 4;
    assert!(loudness(&burst[..quarter]) > 20.0 * loudness(&burst[3 * quarter..]));
}

#[test]
fn silence_hears_everything() {
    let mut audio = Audio::silent();
    audio.hear(&cue(LAVA, "LavaBurnEffect", Kind::Add));
    audio.hear(&cue(DAMAGE, "SimpleDamageEffect", Kind::Execute));
    audio.quiet();
    assert!(audio.problems().is_empty());
}

/// Linux has sound too. A machine without a device, such as CI, gets the error of rodio.
#[test]
fn open_asks_rodio_on_every_platform() {
    match Audio::open(&[]) {
        Ok(audio) => assert!(audio.problems().is_empty()),
        Err(e) => assert!(e.starts_with("no sound: "), "{e}"),
    }
}
