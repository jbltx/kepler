---
default: minor
---

# A block carries code and resources

A block can now bring a `kepler-sdk` crate in `systems/`, with each system and the parts it declares in `block.toml` under `[[system]]`, as well as glTF models, WGSL shaders, render stages, screens and input documents. Nothing in a block runs while it is added, and it still never replaces a file of the game.
