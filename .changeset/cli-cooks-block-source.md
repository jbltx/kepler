---
default: minor
---

# `kepler play` and `serve-game` cook a block's script crate

A block's `code` in `project.toml` may now be the `Cargo.toml` of its script crate. The CLI cooks it each time it reads the project, in the user's cache folder, or the one `KEPLER_CACHE` names, so a project needs no built wasm in git.
