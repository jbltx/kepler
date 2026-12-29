---
default: minor
---

# Render samples for ambient occlusion, bloom, anti-aliasing, stages from data and two views

`kepler-render-samples` has six more scenes, each with `?sample=<name>` in the browser:

- `occlusion`: a room with corners, pillars, stairs and a table, with GTAO on and off, and the occlusion buffer alone.
- `bloom`: a street at night with lamps, lit windows and a fire. A dial sets the exposure, and the split screen puts light cut at 1 beside ACES.
- `antialiasing`: wires, a fence and black and white tiles, with FXAA and a zoomed inset of big pixels.
- `custom`: outlines from the edges of depth and normals, and a vignette, each a `stage.toml` and WGSL in `samples/render/stages`, loaded as a block's files would be.
- `presets`: waits for quality presets that a game defines.
- `multiview`: the room from a stereo pair of eyes, or from two cameras far apart, through the same stages.
