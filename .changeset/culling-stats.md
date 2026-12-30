---
default: patch
---

# The stats say what culling on the graphics card did

`Stats::culling` says whether culling ran in the frame, how long it still rests, how many triangles it may hide against what its first pass costs, and what the card said of a recent frame: the instances each pass drew and the triangles hidden. Each of culling's passes has its own time. `kepler-render-samples --bench --trace` prints all of it for each frame, with how long the draw took on the clock.
