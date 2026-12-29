---
default: minor
---

# The graphics card culls figures that the view or other figures hide

Figures that don't blend are tested on the graphics card, each instance against the view and against a pyramid of the depth of what was visible in the last frame. Only those that show are drawn, with indirect draws: several batches in one where the card allows it, one per batch in a browser. The picture stays the same, to the last bit.
