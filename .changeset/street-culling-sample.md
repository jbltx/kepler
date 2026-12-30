---
default: patch
---

# A render sample where culling on the graphics card pays

`street` stands two million triangles of figures in yards behind houses. `--bench` measures its frame with culling and once more without it. `Renderer::set_culling` turns culling off or on for a game that wants to compare, and the samples keep the scene of the last frame while nothing it depends on changes.
