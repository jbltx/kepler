---
default: patch
---

# Lamps at the sides of a jittered picture no longer blink, and the narrowest spots keep their full light

With a jittered camera, the outer clusters reach half a pixel past the picture, so a small lamp just outside it is not culled from the pixels it lights. A spot narrower than about 0.00035 rad is no longer dimmed to a quarter on its axis.

`Clusters::jittered` lists the lamps as the renderer does for a jittered picture of a given size.
