---
default: minor
---

# Figures are skinned on the graphics card

A `Figure` takes a `Skin`: four joints and weights for each vertex, and the matrix of each joint. The renderer moves the vertices in a compute pass before it draws, so the processor no longer moves every vertex of every character each frame. `Figure::skinned` does the same on the processor, for tests. `Model::rig` gives the matrices of a pose. A `Figure` written out field by field now needs `skin: None`.
