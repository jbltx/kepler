---
default: minor
---

# Quality presets as data, switched at run time

A game names its own presets in a `presets.toml` next to its `post.toml`: which post stages are on and their parameters, render scale, samples, shadow budget, texture size cap, frame rate and a frame budget. Each platform (desktop, web, Android, iOS, XR) can pick a default and change single values. `post::Presets::check` loads each preset on each platform it names and checks its frame budget. `Renderer::set_preset` switches while the game runs, and frees the targets of the stages a preset turns off. Arena has "low" and "high".
