---
default: minor
---

# Reflections of the sky and of rooms, from reflection probes

Light from all around now comes from cubes of light: a sky made in code, and reflection probes that capture the scene from a point. A smooth metal reflects the room it stands in, with its walls where they should be.

- `Renderer::set_probes` takes up to four `Probe`s: a point and a box, such as a room's walls. Each is captured at the next draw after it is new or changed, and again after `Renderer::capture_probes`. Overlapping probes blend, and the sky lights the rest. Probes are pictures, never state.
- `Renderer::set_environment` lights every frame with a cube of your own instead of the sky.
- The parts are in `kepler_render::ibl`, for blocks: `Cube` (light beyond 1, any size, with smaller levels), `Renderer::capture` into one, and `Filter`, which draws the sky, makes smaller levels, prefilters by GGX for each roughness and makes the light of matt surfaces.
- A white surface in a white world now gives back all the light around it, whatever its roughness: what one bounce of a rough shine loses comes back as diffuse light. Rough metals lit by the sky are a little brighter than before.
- The `materials` sample stands in a room with a probe, and a switch splits the screen to compare without it.

See `docs/render/image-based-lighting.md`.
