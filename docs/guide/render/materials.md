---
title: Materials
order: 2
section: render
---

# Materials and lights

Each `Thing` and `Figure` has a `Material`: `roughness` and `metalness`, from 0 to 1, as glTF's metallic-roughness model has them. A figure can also have a `surface` picture, roughness in green and metalness in blue, which multiplies its material. `Material::PLAIN` is a plastic with a soft shine.

The sun lights each frame, and any number of lights besides it: `Renderer::set_lights`. A `Light` shines all around, in a cone, from far away or from a rectangle, a disc or a tube, and a lamp falls with the square of the distance and fades smoothly to nothing at its `reach`. A pixel reads only the lamps of its cluster. See [lights.md](lights.md).

## The model

`crates/present/render/src/brdf.wgsl` has the BRDF, and `brdf.rs` the same in Rust:

- **Shine.** GGX microfacets, the height-correlated Smith term, Schlick's Fresnel. Reflectance straight on is 0.04 for a dielectric and the colour for a metal. Roughness is at least 0.045.
- **Diffuse.** Lambert, times what the shine leaves on the way in and on the way out: `(1 - E(n·v)) (1 - E(n·l)) / (1 - E_avg)`, where `E` is the shine of a dielectric in a white furnace (Kelemen and Szirmay-Kalos, 2001). glTF's `1 - F(v·h)` makes up to 21% more light than comes in, at flat angles on smooth surfaces. This keeps energy and reciprocity. A metal has no diffuse light.
- **Light from all around.** The sky made in code and reflection probes, prefiltered for each roughness. The split-sum table (`brdf::SPLIT_SUM`, 16 × 16) weighs its reflection, and what one bounce of the shine loses comes back as diffuse light. See [image-based-lighting.md](image-based-lighting.md).

## The numbers

The tests of `brdf.rs` measure the model, not pictures of it:

| Test | What holds |
|---|---|
| The facets cover the surface once | `∫ D(h) n·h dh = 1` for every roughness |
| Weak white furnace (Heitz 2014) | `∫ G1(v) D(h) max(v·h, 0) / n·v dh = 1` for every roughness and view, so Λ belongs to D |
| White furnace of the shine | A white metal gives back at most 1. Roughness up to 0.1 keeps more than 99%. Rougher keeps less, because the model leaves out the light that bounces between facets |
| The roughest shine straight on | Exactly `1 - ln 2`, the known value at α = 1 |
| White furnace of a dielectric | Shine and diffuse together give back 1, within 1% |
| Reciprocity | `f(v, l) = f(l, v)` within 1e-5 |
| The split-sum table | Is the integral within 2e-3. Two ways of integrating, by GGX's distribution and by plain steps, agree |
| The shader gives the same numbers | A compute pass runs `brdf.wgsl` on 360 cases. It gives what `brdf.rs` gives within 1e-3 (1e-2 on the peak of a mirror, which is hundreds high). A machine without a graphics card checks only the calls |

## For post effects and other shaders

Post passes read `surface`: roughness in red, metalness in green, 1 in alpha, 0 for the sky. Screen-space reflections need it.

`brdf.wgsl` stands alone but for the tables. `brdf::wgsl(group, binding)` declares them before it, as a read-only storage buffer that `brdf::tables` makes, not as arrays in the code: as `var<private>`, each pixel fills its own copy, which made the scene pass twenty times slower on Apple's GPUs. The shader that filters cubes takes both. `split_sum` reads the table between its places, and `brdf::directional_albedo` gives it at any place, for a finer table.
