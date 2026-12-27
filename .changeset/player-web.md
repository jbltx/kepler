---
default: minor
---

# The player in a browser

`node apps/player/web/run.mjs` builds the player for a browser with WebGPU and serves it on localhost. It plays the same scene as the window, with the same keys and mouse, and has the same state hash after each tick. `run.mjs check` compares these hashes, and `kepler-player --hashes <n>` prints them.
