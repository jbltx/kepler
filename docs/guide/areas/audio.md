---
title: Audio
order: 4
section: areas
---

# Audio

`kepler-audio` plays the sounds of gameplay cues, natively and in a browser, on [rodio](https://github.com/RustAudio/rodio). It reads cues from snapshots and never writes state: a game sounds the same with or without a sound card, and its hashes don't know about it.

## Cues

The project's `sounds.toml` says which sound each cue plays. The engine ships no entries. The game reads it with `Sounds::new` and passes each cue event that UGAS sends to `Audio::hear`.

```rust
use kepler_audio::{Audio, Cue, Kind, Sounds};

let sounds = Sounds::new(r#"
    [[sound]]
    tag = "GameplayCue.Unit.Damage"
    effect = "GE_Damage"    # only for this effect; leave it out for any
    file = "hit.wav"
    placeholder = "noise"   # noise, drone or knock, until the file is there
    volume = 1.0
"#).unwrap();
// Without a device, as in a test. `Audio::open` takes the default one.
let mut audio = Audio::silent(sounds);
audio.hear(&Cue::new("GameplayCue.Unit.Damage", "GE_Damage", Kind::Execute));
```

An entry for one effect comes before the one for any effect with its tag. A sound with `looping = true` plays from the cue's `Add` until the last effect that holds it is gone. A sound without its file yet plays a placeholder made in code.

The player tells each cue once. In a run that guesses, peer to peer or ahead of a server, a tick can run again. A cue with the same tick, entity and content then doesn't play again, one that never happened fades out, and one that only the corrected run has starts late. A loop follows what its entity shows now, so it also starts for a player who joined after the cue's `Add`, and never goes on after the entity is gone. For a caller with the same need, `Audio::hear_as` names the sound of a cue with a number, and `Audio::fade` fades it out.

Sounds are WAV files. A browser starts audio only after a click or a key, so the player opens its sound at the first input.
