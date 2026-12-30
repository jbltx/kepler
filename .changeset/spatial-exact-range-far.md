---
default: patch
---

# A target exactly at the range is within, also very far away

`overlap_sphere` and `overlap_cone` settle a distance that equals the range exactly, without rounding. Before, a target at `[8589096156, 7512400000, 0]` was left out of a sphere of radius `11410903844`, its exact distance, because the squares rounded up. A way a hair longer than the range is now left out even where its square rounds down to the range's.
