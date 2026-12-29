---
title: Image-based lighting
order: 4
section: render
---

# Image-based lighting and reflection probes

Light from all around comes from cubes of light: the sky, made in code, and reflection probes, which capture the scene from a point. They are built from small parts in `kepler_render::ibl`, as post effects are built from passes, so a block can combine them in its own way.

Probes are pictures, never state: the simulation knows nothing of them.

## The parts

| Part | Where | What it does |
|---|---|---|
| Cube targets | `ibl::Cube`, `Renderer::capture` | Cubes of light beyond 1 (16-bit floats), any size, with smaller levels, one or an array. `capture` draws the scene into one from a point, over the sky. `Cube::paint` fills one from a function of the direction |
| Smaller levels | `Filter::downsample` | Each level from the one above it |
| Prefilter | `Filter::specular` | For each level, the light around weighed by the GGX lobe of roughness `level / (levels - 1)`, with n = v = r as the split sum has it. The first level is the mirror |
| Irradiance | `Filter::irradiance` | What a white matt surface gives back: the light over the hemisphere, weighed by the cosine |
| Split-sum table | `brdf::SPLIT_SUM` | Made once, 16 × 16, see [materials.md](materials.md) |
| Environment | `Filter::sky`, `Renderer::set_environment` | A sky made in code is the light of every frame: deeper blue towards the zenith, the colour behind the scene at the horizon, the ground below. It has no sun, which lights the scene itself. `set_environment` takes another cube instead |
| Reflection probes | `Probe`, `Renderer::set_probes` | A cube captured at a point, with a box |

The prefilter samples 256 directions for each texel, and the irradiance 1024, from the smaller levels of the source: filtered importance sampling (Křivánek and Colbert, GPU Gems 3, chapter 20), at the level whose texels are as large as the part of the sphere a sample stands for. Their level one larger blurs: it measured 6% from the integral on average and 33% at worst, so the filter doesn't take it.

## Probes

`Renderer::set_probes` takes up to `PROBES` (4). Each probe has its point, the corners of its box, and `fade`, how far outside the box its light fades.

- **Captured once or on demand.** A probe that is new or changed is captured at the next draw, from what it draws but signs: the sky, then the scene, lit by the sun, its shadows and the lamps, and by the environment alone, so one bounce. `capture_probes` captures all again, such as when what they reflect moved. `set_environment` does too. A capture is 128 pixels a face, filtered into 6 levels and a matt cube of 16.
- **Box projection.** A surface reflects what the probe saw as if it all lay on the box: the ray from the point leaves the box somewhere, and the cube is read towards that place from the probe (Lagarde 2012). A room's walls are then where they should be in a mirror, wherever the probe stood.
- **Blending.** A point inside a box takes all of its light from that probe, on the walls and the floor too, and less up to `fade` outside. Where boxes overlap, the probes share. The sky lights what they leave.

## Shine and diffuse light from all around

`around_light` in `ibl.wgsl` weighs the prefiltered light by the split-sum table. A single bounce of the shine loses light on a rough surface: as little as `1 - ln 2` of it stays on the roughest metal. That light comes back as diffuse light (Fdez-Agüera, "A Multiple-Scattering Microfacet Model for Real-Time Image-based Lighting", 2019), and a dielectric's diffuse light is what both leave. So a white surface in a white world gives back all of it. As glTF has it, a surface between dielectric and metal is a mix of both. The sun and the lamps don't get this yet.

## The numbers

| Test | What holds |
|---|---|
| White furnace | A white surface of any roughness and metalness, at any angle, gives back the light around within 1e-3 (`ibl.rs`). In a picture, white spheres of five roughnesses and three metalnesses in an even grey world are that grey within 2 of 255 (`tests/light_around.rs`) |
| The filters keep light | A white world stays white through every level and the matt cube, within 2e-3 |
| Prefilter against a reference | Each level matches the integral of its lobe over every texel of a world with a bright patch and a stripe: within 1.5% on average and 5% at worst. The matt cube matches the integral of the cosine within 2% |
| Box projection | The floor of a room reflects a point of the back wall at the pixel where the capture drew it, which the mirrored direction alone misses (`ibl.rs`). In a picture, a mirror floor shows a red square of the wall where its mirror image lies, and not without the probe, nor with a box too large to say where the walls are |
| Faces | A capture draws a point where a lookup in its direction reads it, on every face |
| The shader gives the same numbers | A compute pass runs `ibl.wgsl` on 90 cases and gives what `ibl.rs` gives within 1e-3 |
| Frame budget | The `materials` bench, with the probe of its room, see [the samples](https://github.com/jbltx/kepler/blob/main/samples/render/README.md) |

A machine without a graphics card checks only the calls of the tests that draw.
