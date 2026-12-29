---
default: patch
---

# Box projection keeps a ray that leaves a face at a grazing angle

A reflection ray that leaves a face of a probe's box almost along it now looks up the probe where it leaves, not at another face.
