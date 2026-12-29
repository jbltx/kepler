---
default: patch
---

# GTAO keeps its occlusion on the right side of a silhouette

The half-size depth that guides GTAO's blur and upsample is now the pixel the occlusion was found at, not the average of four. A `reduce` step takes `how = "first"` for that: the top-left pixel of each block.
