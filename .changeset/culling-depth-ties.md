---
default: patch
---

# Culling on the graphics card keeps the draw order on depth ties, and counts its depth pyramid

Of two figures at the same depth, the first still wins with culling on, whatever the last frame saw. `Stats::target_bytes` now counts the depth pyramid of the culling.
