---
title: Audio
order: 4
section: areas
---

# Audio

`kepler-audio` plays the sounds of gameplay cues, natively and in a browser, on [rodio](https://github.com/RustAudio/rodio). It reads cues from snapshots and never writes state: a game sounds the same with or without a sound card, and its hashes don't know about it.

## Cues

The game passes each cue event that UGAS sends to `Audio::hear`, which plays the sound that `SOUNDS` gives for it.

```rust
use kepler_audio::{Audio, Cue, Kind};

// Without a device, as in a test. `Audio::open` takes the default one.
let mut audio = Audio::silent();
audio.hear(&Cue::new("GameplayCue.Character.Damage", "SimpleDamageEffect", Kind::Execute));
```

A cue that comes and goes, such as standing in lava, loops its sound until the last effect that holds it is gone. A sound without its file yet plays a placeholder made in code.

Sounds are WAV files. A browser starts audio only after a click or a key, so the player opens its sound at the first input.
