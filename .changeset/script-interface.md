---
default: minor
---

# Write damage formulas and ability tasks in Rust

The new crate `kepler-sdk` is all that a script needs. An `ExecCalc` is a damage formula, and a `Task` is a step of an ability that waits for something. The same source runs as wasm and as native code, and both give the same bits. A script that fails changes nothing in the game, and its error has a name.
