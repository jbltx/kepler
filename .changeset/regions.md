---
default: minor
---

# Regions say who enters, stays and leaves

The new crate `kepler-spatial` has `Regions`, a part of the world for areas such as a lava block. Each update lists who entered, who stayed and who left, always in the same order. Who is inside is saved with the world, so nobody enters twice after a restore. A body that is fast enough to pass a thin region within one tick isn't seen. The documentation says how thick a region must be.
