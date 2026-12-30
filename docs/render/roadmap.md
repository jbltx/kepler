# Render roadmap

Kepler aims at the picture quality of current big games, such as path-traced open worlds, on any platform it targets. Most effects come from blocks. The engine's job is to be ready for them: each effect below needs inputs and primitives that exist, are tested and stay stable.

Each feature is proven by a number, never by eye: a reference to match, an error to stay under, a frame budget to hold.

## Tiers

Quality presets ([#423](https://github.com/jbltx/kepler/issues/423)) pick a tier per platform.

| Tier | Runs on | Lighting |
|---|---|---|
| Wide | Web, phones, every desktop | PBR, reflection probes, shadows, surface cache GI traced in compute |
| High | Native with hardware ray tracing | Adds ray-traced reflections and shadows, many emissive lights, ReSTIR GI |

## Pipeline

Clustered forward: lights are binned into a 3D grid of clusters, and the forward pass reads only its cluster's lights ([#501](https://github.com/jbltx/kepler/issues/501)). An optional depth prepass and a thin material buffer ([#506](https://github.com/jbltx/kepler/issues/506)) give post stages and GI the inputs of a G-buffer. MSAA and transparency keep working, with less bandwidth than deferred. A deferred path can come as a block.

## Done

| Feature | Where |
|---|---|
| Post chain with primitives, any number of views | [post-effects.md](../guide/render/post-effects.md) |
| GTAO, bloom, ACES tone mapping, FXAA | [post-effects.md](../guide/render/post-effects.md) |
| Clustered forward: any number of point, spot and parallel lights, colour temperature | [lights.md](../guide/render/lights.md) |
| Shadows for each light type in one atlas with a budget per frame: cascades, cubes, spots, cookies | [lights.md](../guide/render/lights.md#shadows) |
| Area lights: rectangles, discs and tubes with LTC, soft shadows, and shadow views that draw only what they see | [lights.md](../guide/render/lights.md#area-lights) |
| Image-based lighting and reflection probes | [image-based-lighting.md](../guide/render/image-based-lighting.md) |
| Instancing: figures with the same mesh and look share one draw, first part of [#507](https://github.com/jbltx/kepler/issues/507) | `samples/render` `crowd` |
| Culling on the graphics card: two passes with a pyramid of the farthest depth, per instance, and indirect draws (multi-draw where the card has it), second part of [#507](https://github.com/jbltx/kepler/issues/507) | `culling_on_the_card_never_hides_what_shows` in `kepler-render` |
| Render samples with split screens and benches | `samples/render` |

## Planned, in order

The first four change the same lighting shader, so they go one at a time.

| Feature | Issue |
|---|---|
| PBR: GGX with roughness and metalness, point and spot lights | [#447](https://github.com/jbltx/kepler/issues/447) |
| Every light type with shadows, many lights per frame | [#501](https://github.com/jbltx/kepler/issues/501) |
| Real-time GI from a surface cache traced in compute | [#502](https://github.com/jbltx/kepler/issues/502) |
| More post effects: TAA, SSR, depth of field, motion blur, auto exposure, grading, fog, outlines, camera effects | [#409](https://github.com/jbltx/kepler/issues/409) |
| MSAA samples, or none | [#448](https://github.com/jbltx/kepler/issues/448) |
| Several views through one chain | [#449](https://github.com/jbltx/kepler/issues/449) |
| ReSTIR GI on hardware ray tracing, optional | [#504](https://github.com/jbltx/kepler/issues/504) |

## Engine readiness, by group

What a block needs before it can build each effect.

| Group | Effects it allows | Engine parts | Issue |
|---|---|---|---|
| Scene inputs and materials | TAA, motion blur, SSR, refraction, fog, any custom look | Motion of moving things, a material buffer with free bits, custom material WGSL, shadow maps and lights as pass inputs, scene colour before transparents | [#506](https://github.com/jbltx/kepler/issues/506) |
| Large worlds | Open worlds, crowds, dense detail | Instancing, GPU culling, indirect draws, LODs, impostors, meshlets, streaming with a memory budget | [#507](https://github.com/jbltx/kepler/issues/507) |
| Resolution | Upscaling, frame generation | Internal resolution apart from output, dynamic resolution, an upscaler slot, depth, motion and UI kept apart | [#508](https://github.com/jbltx/kepler/issues/508) |
| Ray tracing | Traced reflections and shadows, emissive lights, ReSTIR | Acceleration structures, ray queries, a compute fallback scene with the same interface, a denoiser | [#509](https://github.com/jbltx/kepler/issues/509) |
| Volumes, sky and weather | Fog, light shafts, clouds, rain, wet streets | Froxel volumes, participating media, a physical sky, weather inputs | [#510](https://github.com/jbltx/kepler/issues/510) |
| Surfaces and transparency | Decals, graffiti, glass, mirrors, water, terrain | Decals into the material buffer, parallax and displacement, sorted and order-independent transparency, refraction, planar reflections | [#511](https://github.com/jbltx/kepler/issues/511) |
| Characters | Skin, eyes, hair, cloth | Subsurface diffusion, eye refraction, strand hair, sheen | [#512](https://github.com/jbltx/kepler/issues/512) |
| Particles and effects | Sparks, smoke, holograms, magic | Compute particles, sorting, soft and lit particles, trails, driven by gameplay cues | [#513](https://github.com/jbltx/kepler/issues/513) |
| Output | HDR screens | HDR10 and scRGB, wide colour, UI after tone mapping | [#514](https://github.com/jbltx/kepler/issues/514) |

## Rules for all of it

- Presentation only. Nothing here writes game state or changes a state hash.
- No dependency on one vendor. Vendor features (DLSS, XeSS, a platform's ray tracing) are blocks with an open fallback.
- Techniques come from public papers and talks.
- Every view counts the same, so stereo and XR need no special case.
