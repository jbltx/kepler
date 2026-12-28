---
default: minor
---

# Fireball and lava can be heard and seen

The new crate `kepler-audio` plays the sound of each gameplay cue with rodio, natively and in a browser. A browser plays only after the first click or key, so the player opens the device then. Linux stays silent for now: cpal needs the ALSA headers there, and CI doesn't have them yet.

- `kepler_audio::SOUNDS` says which WAV file each cue tag plays. Until a file is there, a placeholder made in code plays: a burst of noise for a fireball hit, a thud for a claw, a rumble loop for lava.
- `Arena::cues` gives the cues of the last tick, with the names of their tag and effect.
- Lava's documents have no cue yet, so the player tells `GameplayCue.Lava.Burn` while somebody burns.
- A cue that executes on somebody flashes there, and embers jump out of the lava around whoever stands in it.
- Sound and effects only read the game, so no state hash changes.
