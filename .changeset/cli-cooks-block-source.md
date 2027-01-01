---
default: minor
---

# `kepler play` and `serve-game` cook a block's script crate

A block's `code` in `project.toml` may now be the `Cargo.toml` of its script crate. The CLI cooks it into the project's `.kepler/cooked` when the module is missing or older than the crate's files, so a project needs no built wasm in git.
