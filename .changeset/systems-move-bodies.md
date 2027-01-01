---
default: minor
---

# Block systems move bodies

A system's `Tick` has `set_pose` and `set_velocity`. Like the questions about bodies, they need no declared part. Physics has `set_transform` and `set_velocity` underneath. A body keeps its velocity when it moves, wakes, and wakes what rested on it. Setting a body of an entity that has none fails with "entity … has no body". The velocity of a static body can't be set.
