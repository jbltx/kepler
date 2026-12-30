---
default: minor
---

# Instances of a figure cost the processor its vertices once a frame

`Figure::positions` and `Figure::normals` are now `Arc<[Vec3]>`, as `indices` and `uvs` already were. Figures that clone one mesh share these, so the renderer finds that they share a draw by comparing pointers, not every vertex. It also finds the sphere around a mesh once for its draw, and moves it to each instance, instead of reading the positions of each instance twice.

Code that builds figures from a `Vec<Vec3>` adds `.into()`. To keep the gain, clone the figure or its `Arc`s for each instance rather than a `Vec` of positions.
