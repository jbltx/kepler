//! Which sound each cue plays, and when.

use kepler_audio::{
    Action, Audio, Cue, Kind, Placeholder, RATE, Sound, Sounds, Voices, synthesize,
};

const DAMAGE: &str = "GameplayCue.Unit.Damage";
const BURN: &str = "GameplayCue.Unit.Burn";
const SOUNDS: &str = include_str!("fixture/sounds.toml");

fn sounds() -> Sounds {
    Sounds::new(SOUNDS).unwrap()
}

fn sound(tag: &str, effect: &str) -> Sound {
    sounds().get(tag, effect).unwrap().clone()
}

fn cue(tag: &str, effect: &str, kind: Kind) -> Cue {
    Cue::new(tag, effect, kind)
}

#[test]
fn a_cue_picks_the_entry_of_its_effect_first() {
    let sounds = sounds();
    let hit = sounds.get(DAMAGE, "GE_Damage").unwrap();
    assert_eq!(
        (hit.file.as_str(), hit.placeholder, hit.looping, hit.volume),
        ("hit.wav", Placeholder::Noise, false, 1.05)
    );
    let burn = sounds.get(BURN, "GE_Burn").unwrap();
    assert_eq!(
        (burn.file.as_str(), burn.placeholder, burn.looping),
        ("burn.wav", Placeholder::Drone, true)
    );
    // Another effect with the tag of the hit sounds different.
    let strike = sounds.get(DAMAGE, "GE_Strike").unwrap();
    assert_eq!(strike.file, "strike.wav");
    assert_eq!(sounds.get("GameplayCue.Nothing", "GE_Damage"), None);
    assert!(sounds.loops(BURN, "") && !sounds.loops(DAMAGE, "GE_Damage"));
    assert_eq!(sounds.len(), 3);
}

#[test]
fn the_engine_ships_no_sounds() {
    let none = Sounds::default();
    assert!(none.is_empty());
    assert_eq!(Sounds::new("").unwrap(), none);
    let mut voices = Voices::default();
    assert_eq!(voices.cue(&cue(DAMAGE, "GE_Damage", Kind::Execute)), None);
}

#[test]
fn defaults_fill_what_an_entry_leaves_out() {
    let sounds = Sounds::new("[[sound]]\ntag = \"T\"\nfile = \"t.wav\"\nplaceholder = \"knock\"\n");
    let sound = sounds.unwrap().get("T", "any").unwrap().clone();
    assert_eq!(
        (sound.effect, sound.looping, sound.volume),
        (None, false, 1.0)
    );
}

#[test]
fn wrong_sounds_say_what_is_wrong() {
    let entry = |tag: &str, effect: &str, file: &str, extra: &str| {
        format!(
            "[[sound]]\ntag = \"{tag}\"\n{effect}file = \"{file}\"\nplaceholder = \"noise\"\n{extra}\n"
        )
    };
    let error = |text: String| Sounds::new(&text).unwrap_err();
    let twice = entry("A", "", "a.wav", "") + &entry("B", "", "a.wav", "");
    assert_eq!(
        error(twice),
        "sounds.toml: a.wav: another sound has this file"
    );
    for volume in ["0.0", "-1.0", "4.5", "nan"] {
        let loud = entry("A", "", "a.wav", &format!("volume = {volume}"));
        assert!(
            error(loud).ends_with("its volume isn't above 0 and at most 4"),
            "{volume}"
        );
    }
    let hidden = entry("A", "", "a.wav", "") + &entry("A", "effect = \"E\"\n", "b.wav", "");
    assert!(error(hidden).ends_with("comes first and hides it"));
    let effect = "effect = \"E\"\n";
    let same_effect = entry("A", effect, "a.wav", "") + &entry("A", effect, "b.wav", "");
    assert_eq!(
        error(same_effect),
        "sounds.toml: b.wav: another entry has its tag and effect, and comes first"
    );
    let same_tag = entry("A", "", "a.wav", "") + &entry("A", "", "b.wav", "");
    assert_eq!(
        error(same_tag),
        "sounds.toml: b.wav: another entry has its tag and effect, and comes first"
    );
    let other_effect =
        entry("A", effect, "a.wav", "") + &entry("A", "effect = \"F\"\n", "b.wav", "");
    assert!(Sounds::new(&other_effect).is_ok());
    let fire = "[[sound]]\ntag = \"A\"\nfile = \"a.wav\"\nplaceholder = \"burst\"\n";
    assert!(error(fire.into()).starts_with("sounds.toml: "));
    let unknown = entry("A", "", "a.wav", "pitch = 2");
    assert!(error(unknown).contains("pitch"));
}

#[test]
fn a_hit_plays_once() {
    let mut voices = Voices::new(sounds());
    let sound = sound(DAMAGE, "GE_Damage");
    let hit = cue(DAMAGE, "GE_Damage", Kind::Execute);
    assert_eq!(voices.cue(&hit), Some(Action::Play(sound.clone())));
    assert_eq!(voices.cue(&hit), Some(Action::Play(sound)));
    let end = cue(DAMAGE, "GE_Damage", Kind::Remove);
    assert_eq!(voices.cue(&end), None);
    assert_eq!(
        voices.cue(&cue("GameplayCue.Nothing", "X", Kind::Execute)),
        None
    );
}

#[test]
fn a_burn_drones_while_anybody_burns() {
    let mut voices = Voices::new(sounds());
    let burn = sound(BURN, "GE_Burn");
    let [add, remove, tick] =
        [Kind::Add, Kind::Remove, Kind::Execute].map(|kind| cue(BURN, "GE_Burn", kind));
    // Out before in changes nothing.
    assert_eq!(voices.cue(&remove), None);
    assert_eq!(voices.cue(&add), Some(Action::Start(burn.clone())));
    // A second one burns, and a burn each second.
    assert_eq!(voices.cue(&add), None);
    assert_eq!(voices.cue(&tick), None);
    assert_eq!(voices.cue(&remove), None);
    assert_eq!(voices.cue(&remove), Some(Action::Stop(burn.clone())));
    assert_eq!(voices.cue(&remove), None);

    assert_eq!(voices.cue(&add), Some(Action::Start(burn.clone())));
    assert_eq!(voices.clear(), [Action::Stop(burn.clone())]);
    assert_eq!(voices.clear(), []);
    assert_eq!(voices.cue(&add), Some(Action::Start(burn.clone())));
}

#[test]
fn placeholders_are_short_loud_enough_and_the_same_each_time() {
    for (placeholder, seconds) in [
        (Placeholder::Noise, 0.4),
        (Placeholder::Drone, 2.0),
        (Placeholder::Knock, 0.18),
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
fn the_drone_loops_without_a_click() {
    let drone = synthesize(Placeholder::Drone);
    let step = |a: f32, b: f32| (a - b).abs();
    let biggest = drone
        .windows(2)
        .map(|w| step(w[0], w[1]))
        .fold(0.0, f32::max);
    let seam = step(drone[drone.len() - 1], drone[0]);
    assert!(
        seam <= biggest * 1.5,
        "{seam} at the seam, {biggest} elsewhere"
    );
}

#[test]
fn a_burst_dies_away() {
    let burst = synthesize(Placeholder::Noise);
    let loudness = |part: &[f32]| part.iter().map(|s| s * s).sum::<f32>() / part.len() as f32;
    let quarter = burst.len() / 4;
    assert!(loudness(&burst[..quarter]) > 20.0 * loudness(&burst[3 * quarter..]));
}

#[test]
fn silence_hears_everything() {
    let mut audio = Audio::silent(sounds());
    audio.hear(&cue(BURN, "GE_Burn", Kind::Add));
    audio.hear(&cue(DAMAGE, "GE_Damage", Kind::Execute));
    audio.quiet();
    assert!(audio.problems().is_empty());
}

/// Linux has sound too. A machine without a device, such as CI, gets the error of rodio.
#[test]
fn open_asks_rodio_on_every_platform() {
    match Audio::open(sounds(), &[]) {
        Ok(audio) => assert!(audio.problems().is_empty()),
        Err(e) => assert!(e.starts_with("no sound: "), "{e}"),
    }
}

#[test]
fn what_plays_says_what_it_was_made_with() {
    use kepler_audio::{Graph, space};
    assert_eq!(Graph::new(RATE, 60).rate(), RATE);
    let quiet = space::Space {
        doppler: 0.0,
        ..space::Space::default()
    };
    assert_eq!(space::Scene::new(quiet).space(), &quiet);
    // The player opens the sounds again from a silent one, once the person lets it play.
    let audio = Audio::silent(sounds()).with_space(quiet);
    assert_eq!(audio.sounds(), &sounds());
    assert_eq!(Voices::new(sounds()).sounds(), &sounds());
}
