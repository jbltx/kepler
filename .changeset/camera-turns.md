---
default: minor
---

# A camera can turn only with the heading of what it follows

A camera of `presentation.cameras` has `turns`: `all`, the default, turns its offset and facing with the whole rotation of what it follows; `heading` only with its turn about the up axis, so that it stays level behind a body that rolls; `none` with neither. Only a camera that follows something can set it.
