---
default: minor
---

# Enter starts a new round in a live run of arena

In `kepler play arena --hub`, the hero's page starts a new round with Enter, after a victory or a defeat or at any time. Before, nothing could, and a page that opened again showed the same end.

- `kepler_arena::Input::Restart` starts a new round at its tick, as the scene starts. The tick goes on, so a replay plays through it and its snapshots still load. The new round's randomness follows from the state.
- The host puts it into the journal at its tick, like any key of the hero. `kepler replay check` plays through it.
- A player session keeps driving its goblin. Its last decision ended with the round.
- A page that opens later sees the round that runs now.
- Replays without a restart keep their bytes and hashes.
