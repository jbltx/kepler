---
default: major
---

# Animation states are the project's `states.toml`

`kepler-anim` no longer fixes what a character does. `Doing` is now a state of the project's `States`, read from a `states.toml` with `States::new`: each state names its clips, whether it loops, the sign that picks it, `otherwise`, `after` and a `role` for whoever plays the clips (`States::role`). `States::when` gives the state of a sign. `Clips::new` and `Clips::fit` take the `States`, `States::of` replaces `Doing::of` and `Signs`, `Animator::after` replaces `Animator::rising`, and `CLIPS` is gone. Whether a clip loops is now `Clip::loops`, which `Clips::fit` sets.
