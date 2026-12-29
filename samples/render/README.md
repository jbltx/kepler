# Render samples

Small scenes that each show one feature of the renderer. Each runs in a window, in a browser with
`?sample=<name>`, and as a picture without a screen. All geometry and pictures are made in code.

| Sample | Shows |
|---|---|
| `materials` | Spheres from dark to light, with pictures of colour, roughness and metalness, normal maps and both. Behind them a grid from rough to smooth and from dielectric to metal, and two lamps. They stand in a room open to the sky, which a reflection probe captures. A switch splits the screen: without the probe on the left. |
| `lighting` | A square at night under 256 lamps of every colour temperature, spots from above and the moon as a parallel light. Each pixel reads only the lamps of its cluster. A switch for the shadows of each kind: cascades for the moon, a view for each spot, cubes for the nearest lamps. The spots shine through a window, a cookie. |
| `occlusion` | GTAO in a room with corners, pillars, stairs and a table, and the occlusion buffer alone. |
| `bloom` | A street at night: exposure, bloom, and ACES against light cut at 1. |
| `antialiasing` | Wires, a fence and black and white tiles, FXAA and a zoomed inset. An MSAA switch waits for #448. |
| `custom` | Outlines and a vignette from `stages/`: a `stage.toml` and WGSL each, as a block brings them. |
| `presets` | Waits for quality presets, #423. |
| `multiview` | Two cameras through the same stages, as a stereo pair or far apart. One chain for both waits for #449. |

```bash
cargo run --release -p kepler-render-samples                     # lists them
cargo run --release -p kepler-render-samples bloom               # in a window
cargo run --release -p kepler-render-samples bloom --picture bloom.png
cargo run --release -p kepler-render-samples bloom --picture bloom.png --stats   # with the stats
cargo run --release -p kepler-render-samples -- --bench          # frame budgets at 1920 x 1080
node samples/render/web/run.mjs                                  # the page of all samples
node samples/render/web/run.mjs bench                            # the budgets in headless Chrome
```

The panel lists the switches. 1 to 9 turn them on and off, Tab splits the screen into the picture
without a stage on the left and with it on the right, then compares the next stage. `[ ]` and `; '`
turn the dials, the arrows move the line, H hides the panel, and dragging turns the camera.

The stats at the top right show the frame rate with a graph of the last four seconds, the time of
a frame on the processor and on the graphics card, the time of each stage on the card (clusters,
shadows, scene, each post stage, present), the draw calls and triangles, the lights in sight, the
shadow views drawn, the fullest cluster against its budget of lamps and the memory of the targets.
F hides them. The card's times need timestamps; a card or a browser without them says so. They come
from the renderer's `Stats`, which a game can show too: `Renderer::set_measured` and
`Renderer::stats`.

## Gates

- `tests/picture.rs` draws the key frame of each sample and checks what it shows: rows that change
  with their pictures, a small bright shine on smooth spheres and a wide dim one on rough ones, light
  under a lamp, the room in smooth metal on the side of the split with the probe, darker corners with GTAO, light around a lamp with bloom, fewer steps with
  FXAA, lines and dark corners from the stages of `stages/`, two views that differ, and the split
  screen.
- `--bench` and `run.mjs bench` fail if a stage takes longer than the `budget` of its `stage.toml`,
  or a frame longer than 8 ms.
- The unit tests of `lighting` check that no cluster is over its budget of lamps, so its bench
  measures 256 lamps that all light, and that the moon, every spot and the nearest lamps fill the
  budget of shadows.
- The unit tests of `readout` check the frame rate, the graph and each line of the stats, and those
  of `kepler-render` that the counts match a known scene and that a card without timestamps is
  refused cleanly.
- The unit tests draw every switch and every split of every sample on a device that draws nothing,
  so a wrong shader fails without a graphics card too.

## A sample

A sample is data, see `src/samples/`: switches, dials, the stage that the split compares first, and
a function that gives the scene at a time. `look::passes` turns the switches into post passes: the
split copies the picture before the compared stage and puts both side by side after it.
