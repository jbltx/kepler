---
default: minor
---

# Scripts can't ask the machine

The cook step now also refuses `Path::exists`, `std::fs::metadata`, `std::env::current_dir`, `std::process::id`, `std::thread::current`, `std::io::stdin` and similar calls in a script. Their answer depends on the machine, so a replay could split. The full list is in `crates/sim/clippy.toml`.
