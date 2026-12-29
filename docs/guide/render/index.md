---
title: Rendering
order: 1
section: render
---

# Rendering

`kepler-render` draws on [wgpu](https://wgpu.rs): Metal on a Mac, Vulkan elsewhere, and WebGPU in a browser. Shaders are WGSL. It knows nothing about the simulation: it takes values and gives nothing back, so drawing can't change state.

## What it draws

A `Renderer` draws a list of things and figures, lit by one sun and many lights, as a `View` sees them. `Gpu` is the graphics card, `Screen` a window to draw to, and `Canvas` a picture in memory, as tests use.

- [Materials](materials.md): roughness and metalness, lit by the GGX model.
- [Lights and shadows](lights.md): any number of point, spot and parallel lights, culled in clusters, with shadows in one atlas.
- [Image-based lighting](image-based-lighting.md): light from a sky made in code and from reflection probes.
- [Post effects](post-effects.md): built from small passes, so an effect from a block uses the same parts as the built-in ones.

`Overlay` draws flat quads and glyphs over the picture, for a game's [screens](../areas/ui.md).

## Samples

`samples/render` has a program for each feature, which also writes a picture:

```bash
cargo run --release -p kepler-render-samples -- --help
```
