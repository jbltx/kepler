---
default: minor
---

# Post effects as stages

A post effect is a stage: a `stage.toml` and its WGSL files. A game picks stages, their order and their parameters in a `post.toml`, so a block can add one without changing the engine. `Renderer::set_post` runs them after the scene, which now gives them HDR light, depth and normals. `set_post(None)` turns them off, and a wrong stage is an error that leaves the picture without post effects.
