---
default: minor
---

# `kepler build` makes a native player of a project

`kepler build <project folder> [--out <folder>]` writes and compiles a crate that links the engine's player and each block's script crate, with a copy of the project's data. It plays with the same state hashes as the wasm sandbox of `kepler play`. `kepler-player` is now also a library, whose `run_native` the generated crate calls.
