---
default: minor
---

# The sound of each cue is the project's `sounds.toml`

`kepler-audio` no longer holds a table of sounds. A project writes its own `sounds.toml`, and reads it with `Sounds::new`: each `[[sound]]` names a cue's tag, an effect if it is only for one, a WAV file, a placeholder, whether it loops, and a volume. The engine ships no entries.

`SOUNDS` and `sound_for` are gone: use `Sounds::get`, or `Sounds::loops`. `Audio::open` and `Audio::silent` take the `Sounds`, and `Voices::new` does too. An `Action` holds its `Sound` by value. The placeholders are neutral kinds now: `noise`, `drone` and `knock`, for what were `Burst`, `Rumble` and `Thud`.
