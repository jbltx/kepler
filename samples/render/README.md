# Render samples

Small scenes that each show one feature of the renderer. Each runs in a window, in a browser with
`?sample=<name>`, and as a picture without a screen. All geometry and pictures are made in code.

| Sample | Shows |
|---|---|
| `materials` | Spheres from dark to light, with colour pictures, normal maps and both. Roughness and metalness wait for #447. |

More samples follow: ambient occlusion, bloom and HDR, anti-aliasing, a stage from data, and two
views (#446).

```bash
cargo run --release -p kepler-render-samples                     # lists them
cargo run --release -p kepler-render-samples materials           # in a window
cargo run --release -p kepler-render-samples materials --picture materials.png
cargo run --release -p kepler-render-samples -- --bench          # frame budgets at 1920 x 1080
node samples/render/web/run.mjs                                  # the page of all samples
node samples/render/web/run.mjs bench                            # the budgets in headless Chrome
```

The panel lists the switches. 1 to 9 turn them on and off, Tab splits the screen into the picture
without a stage on the left and with it on the right, then compares the next stage. `[ ]` and `; '`
turn the dials, the arrows move the line, H hides the panel, and dragging turns the camera.

## Gates

- `tests/picture.rs` draws the key frame of each sample and checks what it shows, such as rows of
  spheres that change with their pictures and normal maps, and the split screen.
- `--bench` and `run.mjs bench` fail if a stage takes longer than the `budget` of its `stage.toml`,
  or a frame longer than 8 ms.
- The unit tests draw every switch and every split of every sample on a device that draws nothing,
  so a wrong shader fails without a graphics card too.

## A sample

A sample is data, see `src/samples/`: switches, dials, the stage that the split compares first, and
a function that gives the scene at a time. `look::passes` turns the switches into post passes: the
split copies the picture before the compared stage and puts both side by side after it.
