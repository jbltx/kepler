---
default: minor
---

# Characters can be skinned glTF models, and their clip follows what they do

- `kepler-anim` reads a GLB file: nodes, skins, triangles, base colors and clips. `Model::pose` samples a clip, and `Model::skin` moves the vertices with their joints. `Clips` finds the clip for idle, walking, casting, hit and down by name, so new models drop in without code.
- `kepler-render` draws a `Figure`, a mesh of its own, lit and with shadows: `Renderer::draw_with_figures`.
- `kepler-cook`: `cook_model` checks a model with the engine's loader and stores it by content hash. The store doesn't check the same bytes twice.
- `kepler-player --model hero.glb` draws arena's characters with a model. On the web page, `?figures` draws them as the test model. Poses live only in the picture, so no state hash changes.
