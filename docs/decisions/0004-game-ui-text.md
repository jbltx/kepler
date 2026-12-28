# 4. glyph_brush and taffy for the game's UI

Date: 2026-12-27. Status: accepted.

## Question

Which libraries lay out and draw the text of the game's own screens: health, mana, cooldowns, win and lose, the menu for keys? The screens come from data, so an agent can change them through the hub. They are drawn with our wgpu 31, natively and in a browser. egui stays in the editor.

## Decision

- **glyph_brush 0.7.12** lays out the glyphs, wraps lines and keeps the glyphs in an atlas. It rasterizes with ab_glyph. It doesn't depend on wgpu.
- **taffy 0.17.0** places the boxes, with flexbox only: `default-features = false` and the features `std`, `taffy_tree`, `flexbox` and `content_size`. glyph_brush measures each text for it.
- **`kepler-render` draws the glyphs itself**: an atlas texture of one channel, and a pass of quads after the 3D pass. glyph_brush gives the quads and the parts of the atlas that changed. wgpu_text, MIT, does it with about 600 lines and a short shader, and shows how.

cosmic-text with taffy was the other candidate. It shapes text, so it gets ligatures, scripts like Arabic, and right-to-left lines right. Our screens show short English text in one font that we choose, so we don't need that yet. It would add 700 KB to the gzipped page, against 120 KB for glyph_brush.

## Trial

Scratch crates outside the repository laid out the same HUD: three lines at the top left, and "Victory!" in the middle of the rest. Each made a wgpu 31 device with the player's features, drew or uploaded the HUD into a texture, and read it back. All placed the text where taffy put it.

Each built in release for `aarch64-apple-darwin` and `wasm32-unknown-unknown`, from a clean target folder, with 4 jobs. The M1 Max ran other builds at the same time, with a load of 15 to 38, so differences in time below about 10 s are noise. The browser module went through `wasm-bindgen` 0.2.131, as the player's does. Sizes are of the stripped binary and of the `_bg.wasm`, then gzipped. The player's own wasm is about 6 MB before `wasm-bindgen`.

The font is Ubuntu Light from the crate `epaint_default_fonts`, which egui already brings. It is only for the trial.

| | wgpu alone | + glyph_brush and taffy | + cosmic-text and taffy | + wgpu_text and taffy |
|---|---|---|---|---|
| Crates added, native | 65 in all | 24 | 33 | 25 |
| Crates added, wasm32 | 49 in all | 15 | 34 | 16 |
| Clean build, native | 23 s | 49 s | 45 s | 42 s |
| Clean build, wasm32 | 15 s | 26 s | 32 s | 32 s |
| Binary, native | 4.0 MB | 4.4 MB | 6.1 MB | 4.9 MB |
| `_bg.wasm` | 225 KB | 586 KB | 2,455 KB | 744 KB |
| `_bg.wasm`, gzipped | 59 KB | 183 KB | 762 KB | 219 KB |
| Shaping, bidi, font fallback | | no | yes | no |
| Draws with wgpu 31 | | we write it | we write it | yes |
| License | MIT or Apache-2.0 | Apache-2.0, taffy MIT | MIT or Apache-2.0, taffy MIT | MIT |
| Last release | | 2025-02, ab_glyph 2026-12 | 2026-04 | 2026-12 |

- **cosmic-text** spends most of its size on shaping and reading fonts: harfrust 390 KB, read-fonts and skrifa 520 KB, zeno 190 KB. Laying out, shaping and rasterizing the whole HUD again, with a new font system, took 0.7 ms natively.
- **glyph_brush**: the same with a new brush took 1.8 ms. Natively, its draw cache brings rayon and rand. That is fine in `crates/present`, which never touches state. In wasm32 both are left out.
- **wgpu_text** draws with our wgpu today. But it turns on wgpu's default features, so `dx12` and `gles` too, in every build of the workspace. Each new wgpu would wait for its release.

Every license is in `gates/rules/deny.toml`.

## Not tested

- **The glyph pass in `kepler-render`.** The glyph_brush and cosmic-text spikes copied the glyphs on the CPU and uploaded one texture. That proves the layout and the atlas, but not our pass. It is the first PR of the lane.
- **Drawing in a browser.** The modules build for wasm32, but no page ran them.
- **The game's font.** The repository has none, and the plan asks before any download. It needs a license that lets a closed game ship it, such as OFL or CC0. `deny.toml` only checks crates, so the font gets a line in the lane's PR.
- Text in the 3D world, for part 3. The same atlas should do.

## Options left out

| | Why not |
|---|---|
| glyphon 0.12 | Its last release needs wgpu 30. A device of one version can't draw in a pass of the other. |
| parley 0.14 | Shapes like cosmic-text, with about as many crates. Its API changes in each release. |
| fontdue | Rasterizes and has a simple layout, but no glyph cache for an atlas. We would write that. |
| Text laid out by the browser | Only works on the web. Native would need a second way. |

## What would change it

- **We need another script or shaping**, for example to translate the game, or for speech from a model in another language. Then cosmic-text replaces glyph_brush. taffy, the atlas and the pass stay.
- glyph_brush gets a security problem and no fix. ab_glyph and taffy stay, and we write the cache.
- The screens need more than flexbox, such as grids. taffy has them behind features.
