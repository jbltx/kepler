---
default: minor
---

# Area lights: rectangles, discs and tubes, with soft shadows

`Beam` has three new kinds: `Rectangle`, `Disc` and `Tube`. They shine with linearly transformed cosines, and give out as much light in all as a bulb of the same strength. With `shadows: true` they cast soft shadows from a cube at their middle, softer the larger the light. A frame without area lights draws with a shader that has none of their code, so it costs what it did before.

- A `match` on `Beam` needs the new kinds, or `_`. `Beam::is_area` says whether a beam is one of them.
- A view of the shadows now draws only the things and figures that may cast into it. The picture is the same. `shadow::Plan::drawn_into` gives the list for each view, and `Thing::bounds` and `Figure::bounds` the sphere it tests.
- `brdf::wgsl` declares a third table, `ltc`, and `brdf::tables` fills it. A shader that takes `brdf.wgsl` needs no change.
