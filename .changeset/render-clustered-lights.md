---
default: minor
---

# Hundreds of lights in a frame, culled in clusters

`Renderer::set_lights` now takes up to 1024 lights, not 8. A compute pass bins lamps into 16 × 9 × 24 clusters of the view, and each pixel reads only the lamps of its own cluster, up to 128.

- `Beam::Parallel { toward }` is a light from far away, such as the moon. A frame has any number of them besides the sun.
- `temperature(kelvin)` gives the colour of a black body, such as 2700 for a bulb.
- `cluster::Clusters` shows which lights each pixel reads, such as to check that a scene stays within a cluster's budget.
- `LIGHTS` is now 1024.
- The new `lighting` sample has 256 lamps, spots and the moon.
