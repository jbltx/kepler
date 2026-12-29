---
default: patch
---

# GTAO's half-size depth reads one texel per pixel

The `First` reduction returns the top-left texel at once, instead of first walking the whole block.
