---
default: patch
---

# Culling keeps small figures just in front of a far surface

Far away, one step of the depth buffer is about half a metre. The occlusion test on the graphics card now allows for that, so a small figure just in front of a distant wall still shows.
