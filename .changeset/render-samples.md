---
default: minor
---

# Render samples: one small scene per feature, natively and in a browser

The new crate `kepler-render-samples` in `samples/render` shows features of the renderer, one scene each, made only of code. The first is `materials`: spheres from dark to light, with colour pictures, normal maps and both, under a turning sun.

- `cargo run -p kepler-render-samples <sample>` opens a window, `--picture` draws the key frame to a PNG, and `--bench` measures each stage against its budget at 1920 × 1080.
- `node samples/render/web/run.mjs` builds one page that lists all samples, and shows each with `?sample=<name>`.
- A panel lists the switches of each sample: number keys turn stages and parts of the scene on and off, dials change parameters, and Tab splits the screen into the picture without a stage and with it.
