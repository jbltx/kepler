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

Sounds are WAV files. A browser starts audio only after a click or a key, so the player opens its sound at the first input.
