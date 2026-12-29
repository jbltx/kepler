---
default: patch
---

# Ambient occlusion shows no stripes at a large radius, and open floors stay bright

The `gtao` stage drew stepped streaks around things such as a table once the radius was large, and made all of a floor seen from the side a few percent darker.

- The horizons come from the full-size depth, not from coarser levels of a depth pyramid. A coarse block at an edge has the average depth of both sides, a surface that floats between them, and its blocks form a grid, so long steps drew stripes. The stage no longer builds the pyramid.
- Each frame's occlusion is no longer clamped to 1 before the history averages it. On a surface seen from the side, one slice gives more than 1 and the next less, and the clamp made such floors darker the farther they were.
- The `gtao_occlusion` target can now hold values a little above 1. `apply` clamps them.
