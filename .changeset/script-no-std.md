---
default: minor
---

# Scripts can't use Rust's `std`

A script now starts with `#![no_std]`, so the compiler refuses all that asks the machine, such as the time or a process id, in native builds too. Cook refuses a script without that line, and one with `unsafe` in native code.

- For `String`, `Vec`, `vec!` and `format!`, add `use kepler_sdk::prelude::*;`. Maps are in `kepler_sdk::alloc::collections`.
- Write `math::sqrt(x)` instead of `x.sqrt()`. `kepler_sdk::math` also has `floor`, `ceil` and `trunc` now.
- Tests that need `std` go in the folder `tests`.

Cook also works with a build folder inside the engine's own folders.
