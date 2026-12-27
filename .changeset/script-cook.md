---
default: minor
---

# Cook a script crate into a checked wasm file

`kepler-cook` builds a script crate as wasm and stores it under the SHA-256 of its bytes. It refuses a crate that calls `f64::sin` or anything else that `crates/sim` bans, has a `static`, depends on more than `kepler-sdk`, or doesn't load in the engine.

The same script gives the same bytes, wherever its folder and the engine are. So a script can't use `env!`, `extern` or assembly, or read a file outside its folder.
