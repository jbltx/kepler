---
default: minor
---

# A snapshot with an effect stuck while it ends is refused

An active effect or ability is only marked as ending while `end` or `cancel` runs. A damaged snapshot could store the mark, and the next tick then expired that effect again and again without end. `kepler_ugas::check` now refuses such a state with the new `Unfit::Ending`, which names the entity.
