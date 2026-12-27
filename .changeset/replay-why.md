---
default: minor
---

# Ask why a value is what it is

`kepler replay why <replay> <entity>.<attribute> @<tick> --script <file>` explains a value: what changed the base value, which active modifiers count and in which order, and what holds it at a bound. Behind each it names the effect, the ability, who cast it, and the input that started it. A long history shows the last 10 changes and counts the others, and `--changes` shows more. `--json` is for programs. A game that isn't a scene can use `kepler_replay::why`.

The scenes of `kepler play` have abilities with a cost and a cooldown, `cast` as an input, and channels for modifiers. A replay recorded before this has another content hash, so record it again.

`kepler_ugas::trace` takes notes of what the runtime does and why. They aren't part of the state.
