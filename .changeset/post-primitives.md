---
default: minor
---

# Parts for post effects

`kepler_render::post` has the parts that post effects are made of: full-screen and compute passes over named targets, ping-pong, mip levels, history, jitter, and one set of targets for each view. On top of them are blurs of any radius, square kernels, downsample and upsample chains, dual and Kawase blurs, Sobel edges, average luminance, depth in metres, a depth pyramid, camera motion, bilateral blur and upsample, temporal accumulation and 3D colour tables. A WGSL library gives each pass colour conversions, sampling, positions from depth, noise and sequences. See `docs/render/post-effects.md`.
