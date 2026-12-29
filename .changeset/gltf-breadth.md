---
default: minor
---

# glTF models show what they ask for: lines and points, morph targets, vertex colors, a second UV set, occlusion and emissive pictures, alpha masks and blends, both sides, samplers and texture transforms

`Model` reads strips, fans, loops, lines and points, sparse accessors, `COLOR_0`, `TEXCOORD_1`,
morph targets and the clips that change their weights, cameras and `KHR_lights_punctual`, and every
input of a glTF material but its extensions. `KHR_texture_transform` and `KHR_lights_punctual` may
be required. A `Figure` takes all of it, and the renderer draws it: masked and blended figures,
figures with two sides, each picture with its own UVs, transform and sampler, lines and points.
