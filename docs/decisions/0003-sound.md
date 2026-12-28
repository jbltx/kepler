# 3. rodio for sound

Date: 2026-12-27. Status: accepted.

## Question

Which library plays the sounds of `GameplayCue` events, natively and in a browser? It mixes a few voices at once, starts them quickly, and lives in `crates/present`: it reads cues from snapshots and never writes state, so no sound can change a hash.

## Decision

rodio 0.23.0, pinned, with `default-features = false` and the features `playback` and `hound`, and `wasm-bindgen` in the web build. If we need ogg, `lewton` comes too. A small `kepler-audio` crate in `crates/present` wraps it, so the rest of Kepler only sees `play(cue)`, a volume and a pan.

rodio's default features decode with symphonia, which is MPL-2.0. `gates/rules/deny.toml` doesn't allow that, so they stay off. hound reads WAV and lewton reads ogg, both under MIT or Apache-2.0.

Plain cpal with a mixer of our own was the other candidate. It is the smallest, and rodio runs on the same cpal. But rodio already has what our mixer would need next: resampling a sound to the rate of the device, volume, fades, and decoding.

## Trial

Four scratch crates outside the repository played three tones made in code at once, at a low volume. Each built in release for `aarch64-apple-darwin` and `wasm32-unknown-unknown`, from a clean target folder, with 4 jobs. The M1 Max ran other builds at the same time, with a load of 15 to 30, so the times are rough. The browser module went through `wasm-bindgen` 0.2.131, as the player's does. Sizes are of the stripped binary and of the `_bg.wasm`, then gzipped.

| | Empty crate | cpal 0.18.2 and our mixer | rodio 0.23.0 | Kira 0.12.6 |
|---|---|---|---|---|
| Crates, native | 1 | 16 | 28 | 24 |
| Crates, wasm32 | 11 | 22 | 30 | 31 |
| Clean build, native | 0.5 s | 4.8 s | 6.1 s | 7.4 s |
| Clean build, wasm32 | 1.4 s | 8.2 s | 14.0 s | 13.5 s |
| Binary, native | 343 KB | 602 KB | 687 KB | 806 KB |
| `_bg.wasm` | 19 KB | 162 KB | 262 KB | 243 KB |
| `_bg.wasm`, gzipped | 8 KB | 54 KB | 66 KB | 79 KB |
| Licenses allowed by `deny.toml` | | yes | yes, without default features | no: triple_buffer is MPL-2.0 |
| Last release | | 2026-08 | 2026-10 | 2026-10 |

All three played the three tones together on this Mac. rodio opened its sink in 198 ms with buffers of 512 frames, about 11 ms at 48 kHz, and three `play` calls took 68 µs. cpal opened its stream in 90 ms with the same buffers. Kira's manager was ready in 114 ms.

All three compile for wasm32 without atomics, as the player is built. There cpal uses its Web Audio backend: it fills `AudioBuffer`s on the main thread and schedules them, 2048 frames each by default, about 43 ms. rodio takes the same backend and can ask for smaller buffers.

## Not tested

- **Sound in a browser.** The module builds, but no page played it: that needs a page and a click. A browser starts audio only after a click or a key, so the player opens the sink at the first input.
- **Latency in a browser**, and what a slow frame does to it. The Web Audio backend renders on the main thread, so a frame that takes too long can leave a gap in the sound.
- **Decoding a real file.** The repository has no sound, and the plan asks before any download.
- Linux and Windows.

## Options left out

| | Why not |
|---|---|
| Kira 0.12 | The best mixer of these, with tracks, tweens and effects. But it always needs triple_buffer, and decodes with symphonia, both MPL-2.0. Taking it means adding MPL-2.0 to `deny.toml`, which is the owner's call. |
| oddio 0.7 | No release since October 2023. |
| web-audio-api 1.8 | A native copy of the browser's API. In a browser we would call the real one through `web-sys`, so there would be two code paths. |
| cpal's `audioworklet` backend | Renders off the main thread, but needs wasm atomics, and so `SharedArrayBuffer` and the headers for it on the page. The player has neither. |

## What would change it

- **The owner allows MPL-2.0.** It only asks that changes to those files stay open, so a closed game could still use Kepler. Then Kira is worth a second look for its mixer.
- rodio stops getting releases, or its API changes too often for us. Then cpal and our own mixer go behind the same `kepler-audio` interface. The trial's mixer is 30 lines, and resampling and fades come on top.
- Gaps in the browser that larger buffers can't fix. Then the next step is the `audioworklet` backend, with atomics in the web build.
- A sound that must be part of the game, such as one that a rule waits for. Then it belongs in the simulation as an event, and the library still only plays it.
