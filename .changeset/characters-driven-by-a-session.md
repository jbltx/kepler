---
default: minor
---

# A hub session can drive a goblin

A session with the role `player` takes a character with `drive`, sees what it sees with `sense`, and sends decisions with `act`. The program that runs the game gives the hub a `Stage` for that. In arena a goblin walks, chases whom it sees, or stands. Each decision is an `Input::Decide` in the replay at its tick, so a replay needs no session. A decision holds for 120 ticks, and then the goblin does what it does by itself. Arena's state now holds the decisions, so its state hashes changed. See `docs/characters.md`.
