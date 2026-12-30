---
default: minor
---

# A character can play a clip as it gets up

`Doing::Rising` plays a clip named `rise`, `stand-up` or `get-up` once after `Doing::Down`, while the character only stands. A walk, a hit or a cast ends it at once. `Animator::rising` picks it. A model without such a clip stands at once, as before. In arena, the step to the spawn point after a new life no longer plays one frame of the walk.
