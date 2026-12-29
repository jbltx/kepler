---
default: patch
---

# A narrow spot light keeps its light on its axis, whichever way it points

A cone now compares chords instead of cosines. A cosine near 1 has no precision left in f32. Before, a spot narrower than about 0.0003 rad that pointed along a diagonal such as (1, 1, 0) could give no light on its own axis. The falloff is the same as glTF's.
