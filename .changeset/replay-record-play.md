---
default: minor
---

# Record a run and check it again

`kepler play --script <file>` runs `set`, `advance` and `observe` steps on a UGAS scene and writes a replay. `kepler replay check <replay> --script <file>` plays it again and compares the state hash of every tick and each snapshot. A replay from another build or content is refused, with both hashes in the message. `kepler-replay` holds the file format and works for any game.
