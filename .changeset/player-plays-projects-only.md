---
default: major
---

# The player plays projects only

`kepler-player` no longer holds a game. Started without a project folder, it says in one sentence that it needs one. A pile (`--bodies`) and the skinned test model (`--figure`) still play alone.

- Gone: `--model`, `--key`, `--reset-keys` and `--controls`, and `--join` without a project folder.
- `--replay` and `--preset` now go with a project folder.
- `--marks <project>` measures the markers of each model of the project's figure map, and fails if one is over its limit. `cargo xtask anim [project]` runs it, on `games/arena` if no project is named.
- `kepler_player::marks` gives the same rows to a project's tests.
