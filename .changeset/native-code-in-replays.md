---
default: patch
---

# A native player names its blocks' code in replays as the wasm sandbox does

`kepler build` cooks each block's script crate as `kepler play` does, and writes the hash of its module in the player it makes. The replay header names the code by that hash, as in the wasm sandbox: a replay of other code is refused, and a replay of the same code plays in both. A block whose crate doesn't cook isn't built. `kepler_player::Natives` entries now carry that hash: `(block, script, hash)`.
