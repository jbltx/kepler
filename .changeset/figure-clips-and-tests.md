---
default: minor
---

# A project's characters walk, fall and face their way

A figure of `figures.toml` can take clips from other files (`[[figure.extra]]`, with `in_place` and `markers`), stand off its body (`offset`) and face the way it goes (`turns = "way"`). A state of `states.toml` can ask for what the entity has instead of a sign: `when = { tags = ["State.Down"] }`, `when = { runs = "Push" }` for an ability, or `when = { loses = "Energy", seconds = 0.5 }`. The player now plays the roles `walk` and `run` of a project as fast as the entity goes, and holds its planted feet on the ground. In `kepler-anim`, `States::condition` gives the `When` of a state, and `States::first` picks a state by it.
