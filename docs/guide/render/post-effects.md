---
title: Post effects
order: 5
section: render
---

# Post effects

Post effects in Kepler are built from small parts in `kepler_render::post`. Each part is an ordinary pass, so an effect from a block uses the same parts as the built-in effects.

## The parts

- **Passes and targets.** A `Passes` lists named targets and the passes that write them, in order. A pass is WGSL: a fragment shader that covers its target, or a compute shader that writes it through a storage texture. The chain reads the workgroup size from the shader.
- **Formats and sizes.** `Color` is four 16-bit floats and can be filtered. `Precise` is one 32-bit float, for depth. A target is as large as the frame divided by a number, a fixed size, or a volume.
- **Ping-pong.** A pass that reads and writes the same target gets a second texture. Nothing to declare.
- **Levels.** A target can have mip levels. A pass writes one level and reads another, as a depth pyramid needs.
- **History.** A target with `history` keeps the previous frame. `frame.history` says whether it is there yet. `Chain::clear_history` forgets it after a cut.
- **Jitter.** With `Passes::jitter`, the camera moves inside a pixel each frame, along the Halton sequence in bases 2 and 3.
- **Constant targets.** A target can hold data from the start: a 3D table of colours, or a picture of blue noise.
- **Views.** A frame has one or more views, each with its own camera, jitter, targets and history. Stereo is two views. Nothing assumes one.

The scene gives each view four inputs: `color` (HDR light), `depth` (as the depth buffer holds it), `normals` (world space) and `surface` (roughness in red, metalness in green, 1 in alpha, see [materials.md](materials.md)).

### Primitives

| Primitive | Method | What it does |
|---|---|---|
| Copy | `copy` | Copies a target, filtered when the sizes differ, times a factor |
| Separable blur | `blur` with `Kernel::gaussian` or `Kernel::boxed` | Any radius, across and then down |
| Square kernel | `convolve` | Any odd N × N weights |
| Downsample | `downsample`, `pyramid` | Half size, 13 taps (Call of Duty: Advanced Warfare) |
| Upsample | `upsample` | Tent filter, added to the larger level |
| Dual filter | `dual_blur` | Wide, cheap blur (Bjørge, 2015) |
| Kawase | `kawase` | One pass for each offset |
| Edges | `edges` | Sobel on luma, a value, depth (relative) or normals |
| Luminance | `luminance`, `average_luminance` | Luma and log luma, and their averages in one pixel |
| Reduce | `reduce` | Average, least or most of the pixels each one covers |
| Depth | `linear_depth`, `depth_pyramid` | Depth in metres, and a pyramid of the nearest or farthest |
| Motion | `motion` | How far each pixel moved since the last frame, from the camera |
| Bilateral | `bilateral`, `bilateral_upsample` | Blur and upsample that keep edges of depth |
| Temporal | `accumulate` | Mixes this frame into the history, with an optional neighbourhood clamp |
| Colour table | `grade` with `identity_lut` | Looks colours up in a 3D table |

### The WGSL library

Every pass can call these from `library.wgsl`:

- Colour: `luma`, `srgb_from_linear`, `linear_from_srgb`
- Sampling: `nearest` (also for precise targets), `bilinear`, `pixel_of`, `texel_of`
- Depth and position: `linear_depth`, `view_position`, `world_position`, `view_direction`, `uv_of_view`, `previous_uv`
- Noise and sequences: `interleaved_noise`, `hash`, `random`, `halton`, `r2`

## Effects of games, and what they use

✗ marks a part that is missing.

| Effect | Primitives |
|---|---|
| Ambient occlusion (GTAO) | Built in. Depth pyramid, normals, `view_position`, compute pass, interleaved noise, bilateral blur and upsample, history, motion |
| Screen-space reflections | depth pyramid (nearest), normals, `surface`, `world_position`, colour pyramid, history |
| TAA | jitter, motion, history, `accumulate` with clamp. ✗ motion of things that move on their own |
| Depth of field with bokeh | linear depth, `downsample`, circle of confusion in a pass, gather in a compute pass, bilateral upsample |
| Motion blur | motion, `reduce` (most) into tiles, gather along the motion. ✗ motion of things that move on their own |
| Auto exposure | `average_luminance`, history to adapt over time |
| Colour grading | `grade`, a constant 3D table |
| Tone mapping | Built in. One pass |
| FXAA | Built in. `edges`, then one pass |
| Volumetric fog | compute pass, volume targets, `world_position`, noise, history. ✗ the sun's shadow map as an input |
| God rays | `world_position`, radial blur in a pass, `downsample`, `upsample` |
| Outlines | `edges` on depth (relative) and normals |
| Chromatic aberration | one pass with `bilinear` at three offsets |
| Film grain | `random` or `interleaved_noise`, one pass |
| Sharpening | `convolve`, or contrast-adaptive sharpening in one pass |
| Lens flare | `downsample`, a pass that samples ghosts and a halo, `blur` |
| Bloom | Built in. `pyramid`, `upsample`, a bright pass and an add |
| Subsurface scattering | `bilateral` blur in screen space. ✗ a mask of which surfaces scatter |
| Vignette | one pass |

The missing parts need the scene to write more: a target of motion for things that move, a buffer of materials, and the sun's shadow map. Each is a new input, not a change to the chain.

## Stages

A stage is a post effect as data: a `stage.toml` and its WGSL files, registered by name in `Stages`. Its steps are primitives or passes of its own shaders. Its own targets get the stage's name in front, so two stages never share one by chance.

```toml
# stages/vignette/stage.toml
[parameters]
strength = 0.4
start = 0.5

[[steps]]
use = "pass"
shader = "vignette.wgsl"
entry = "vignette"
reads = { source = "color" }
writes = "color"
values = ["strength", "start"]
```

A read can be `name`, `name@before` for its history, or `name@2` for level 2. A number can be written out or name a parameter. The targets a pass reads are declared before its shader by their names, so the entry points of one file must read the same names.

A game picks its stages, their order and their parameters in its `post.toml`:

```toml
[[stage]]
use = "vignette"
strength = 0.3
```

`Stages::pipeline` turns that into `Passes`, and `Renderer::set_post` runs them after the scene. `set_post(None)` turns post effects off. If a stage is wrong, `set_post` says why and the renderer draws without post effects.

The scene renders into a target of 16-bit floats with 4 samples, resolves light, normals and the surface, and copies the first sample of depth. After the passes, the frame gets `color`, cut to 0 to 1. A stage that maps tones does better than the cut.

## Built-in stages

These come with the engine, as files in `crates/present/render/src/post/stages/`. They use only the parts above.

| Stage | What it does | Made of |
|---|---|---|
| `gtao` | Ground-truth ambient occlusion (Jimenez 2016), with multiple bounces | depth pyramid, a compute pass at half size, bilateral blur, motion, history, bilateral upsample |
| `bloom` | Light above a threshold spreads around | a bright pass, `pyramid`, `upsample` chain, an add |
| `tone_map` | ACES (Hill's fit) maps any light to 0..1 | one pass |
| `fxaa` | Smooths the steps of edges | `edges` on luma, then FXAA where they are |

A `Thing` with `glow` adds its colour times `glow` as light of its own, so that bloom spreads it. Without post effects it changes nothing.

## Budgets

Each `stage.toml` says how many milliseconds a frame of 1920 × 1080 may spend in it. `kepler-player --bench <project>` measures a project natively, and `node apps/player/web/run.mjs bench <project>` measures a project in headless Chrome. Each measures the scene alone, each stage alone, and all of them. They fail if a stage takes longer than its budget, or a frame longer than 8 ms, half of a frame at 60 Hz.

A stage from a block needs a `budget` too, or the bench refuses it.

## Rules

- Present never writes state. A post pass reads targets and writes targets, nothing else.
- Each pass is checked once, when the chain is made: names, sizes, the order of writes and reads, and the WGSL as a browser checks it. A wrong pass gives an error that names it. The game then draws without post effects.
- Every primitive has a test against a reference on the CPU. Run them with `cargo test -p kepler-render post`.
