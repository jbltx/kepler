---
default: minor
---

# A camera can keep several entities in the picture

A camera of `cameras.toml` can `frame` several placement instances and controllers instead of following one. It looks at their middle and moves back until all fit in the picture of each view, with a `margin` around each, between the nearest and the farthest of its `distance`. It moves by time, so one that leaves or comes back doesn't make it jump.
