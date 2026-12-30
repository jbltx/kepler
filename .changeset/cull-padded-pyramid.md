---
default: patch
---

# Occlusion culling hides figures right below a roof

The pyramid of depth that culling tests against is padded so that each level halves exactly. The test reads only the texels that a figure's rectangle covers, no longer the sky above a roof or the alley beside a house, so it hides many more of the figures that don't show.
