---
default: minor
---

# Feet stay where they touch the floor, and hands reach their targets

`kepler-anim` has a small two-bone IK. `Ik` holds each `planted` marker where it touched the floor
until its window ends, then lets go over a tenth of a second. It moves each `reach` marker to the
target that the game gives. A knee or an elbow keeps the side where the clip bends it. `Model::measure`
plays a clip through the same IK when `Play::ik` is set, so the marker gate measures what the
picture shows. The player's picture uses it, and arena's characters have no marker over its limit now.
