---
default: minor
---

# Bloom, tone mapping, FXAA and GTAO

Four built-in post stages: ground-truth ambient occlusion with a depth pyramid, a compute pass and history, bloom, ACES tone mapping, and FXAA on Sobel edges. A `Thing` can `glow`, so that bloom spreads its light. Arena uses all four, from `games/arena/render/post.toml`. `E` in the player, `--no-post`, or `?post=off` on the web turns them off. `kepler-player --bench` and `run.mjs bench` fail when a stage or a frame takes longer than its budget.
