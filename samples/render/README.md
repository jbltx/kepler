# Render samples

Small scenes that each show one feature of the renderer. Each runs in a window, in a browser with
`?sample=<name>`, and as a picture without a screen. All geometry and pictures are made in code.

| Sample | Shows |
|---|---|
| `materials` | Spheres from dark to light, with pictures of colour, roughness and metalness, normal maps and both. Behind them a grid from rough to smooth and from dielectric to metal, and two lamps. They stand in a room open to the sky, which a reflection probe captures. A switch splits the screen: without the probe on the left. |
| `lighting` | A square at night under 256 lamps of every colour temperature, spots from above, the moon as a parallel light, and area lights: a lit panel, a disc and a tube. Each pixel reads only the lamps of its cluster. Shadows of each kind: cascades for the moon, a view for each spot, soft shadows from a cube for each area light, cubes for the nearest lamps. The spots shine through a window, a cookie. |
| `occlusion` | GTAO in a room with corners, pillars, stairs and a table, and the occlusion buffer alone. |
| `bloom` | A street at night: exposure, bloom, and ACES against light cut at 1. |
| `antialiasing` | Wires, a fence and black and white tiles, FXAA and a zoomed inset. An MSAA switch waits for #448. |
| `custom` | Outlines and a vignette from `stages/`: a `stage.toml` and WGSL each, as a block brings them. |
| `particles` | Sparks from the effect document `effects/sparks.toml`: simulated in compute, drawn as billboards. A switch turns them off. |
| `presets` | Waits for quality presets, #423. |
| `multiview` | Two cameras through the same stages, as a stereo pair or far apart. One chain for both waits for #449. |
| `crowd` | 1,600 pawns, trees and balls from three meshes, in many colours, sizes and two materials. Figures with the same mesh and look share one instanced draw. |
| `street` | A street between tall houses, and 1,370 figures of two million triangles, nearly all in the yards behind them. A switch turns on culling on the graphics card, which draws only those that show. It starts off, as the renderer's default: on an M1 Max culling still costs more than it saves here, see #755. |

```bash
cargo run --release -p kepler-render-samples                     # lists them
cargo run --release -p kepler-render-samples bloom               # in a window
cargo run --release -p kepler-render-samples bloom --picture bloom.png
cargo run --release -p kepler-render-samples bloom --picture bloom.png --stats   # with the stats
cargo run --release -p kepler-render-samples -- --bench          # frame budgets at 1920 x 1080
cargo run --release -p kepler-render-samples -- --bench --raw --cpu --size 640x360
                                                                 # only the times, for a program
cargo run --release -p kepler-render-samples -- street --bench --trace --tries 1
                                                                 # and a line for each frame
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

`--bench --trace` prints, on stderr, a line for each frame it measures: how long its draw took on
the clock, waits for the card included, also with `--cpu`; the draw calls and triangles, whether culling ran and why (resting after a frame that didn't
pay, the triangles it may hide and the bytes its first pass costs), what the card said of a frame a
few back (the instances each pass drew, the triangles hidden, and whether that paid), and the time
of each pass. With culling, `cull, early`, `scene, early`, `cull pyramid` and `cull, late` each
have their own time. If the processor time is about the frame's time and the card's is lower, the
frame waits for the processor, not the card.

## Gates

- `tests/picture.rs` draws the key frame of each sample and checks what it shows: rows that change
  with their pictures, a small bright shine on smooth spheres and a wide dim one on rough ones, light
  under a lamp, the room in smooth metal on the side of the split with the probe, darker corners with GTAO, light around a lamp with bloom, fewer steps with
  FXAA, lines and dark corners from the stages of `stages/`, two views that differ, and the split
  screen.
- The unit tests of `particles` run `effects/sparks.toml` from its seed and check every target it
  declares. `tests/picture.rs` checks that the sparks light the air above the grinder and nothing far
  from it.
- `--bench` measures `street/all` once more as `street/all, culling on`, with `Culling::Auto`. It
  has no budget of its own: it is there to see whether culling pays, which it doesn't yet on an M1
  Max (#755). The unit tests of `street` check that the houses hide nine tenths of its triangles
  and that culling turns itself on at 1920 x 1080 once its switch is on. `tests/picture.rs` checks
  that the street looks the same, to the bit, with culling and without.
- `--bench` and `run.mjs bench` fail if a stage takes longer than the `budget` of its `stage.toml`,
  or a frame longer than 8 ms. That holds on a graphics card, which CI doesn't have. A stage counts
  from `<sample>/layers`: the scene drawn into the layers that post effects read, with no stage
  on. Any stage brings those layers, and they cost the scene more than the frame alone, most with
  a heavy shader such as that of area lights (#661). `<sample>/scene` is the frame without them.
- `cargo xtask frames`, the part `frames` of the gate, builds the PR and `main` and times both with
  `--bench --raw --cpu` on Mesa's lavapipe. It fails if all cases take 1.1 times as long as on
  `main` on average, or one case 1.5 times. A PR that makes a case slower on purpose adds a line to
  `slower.txt`. See [the decision](../../docs/decisions/0008-frame-budgets.md).
- The unit tests of `lighting` check that no cluster is over its budget of lamps, so its bench
  measures 256 lamps that all light, and that the moon, every spot, every area light and the
  nearest lamps fill the budget of shadows. A picture test checks that each area light lights the
  square where it faces, and not behind the panel.
- The unit tests of `readout` check the frame rate, the graph and each line of the stats, and those
  of `kepler-render` that the counts match a known scene and that a card without timestamps is
  refused cleanly.
- The unit tests draw every switch and every split of every sample on a device that draws nothing,
  so a wrong shader fails without a graphics card too.

## A sample

A sample is data, see `src/samples/`: switches, dials, the stage that the split compares first, and
a function that gives the scene at a time. `look::passes` turns the switches into post passes: the
split copies the picture before the compared stage and puts both side by side after it.
