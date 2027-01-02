---
default: patch
---

# A replay tells versions of a block's native code apart

`kepler build` puts a fingerprint of each block's script crate in the player it makes, and the replay header names the code by it. A replay of other code is refused, as in the wasm player. `kepler_player::Natives` entries now carry that fingerprint: `(block, script, fingerprint)`.
