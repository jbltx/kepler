---
default: minor
---

# Figures that share a mesh and a look are drawn in one instanced call

The renderer groups the figures of a frame that have the same vertices, indices, pictures, look and pipeline, and draws each group with one instanced call. Colour, material, place, turn and size may differ, as each figure keeps its own instance. A view of the shadows still draws only the instances it sees. Figures that blend stay one draw each, sorted by distance. The new `crowd` render sample draws 1,600 figures from three meshes.
