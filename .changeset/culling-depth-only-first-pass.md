---
default: patch
---

# Culling's first pass draws only the depth

With culling on, the first pass of the scene writes no colour and shades no pixel, except where a mask cuts holes. It used to shade each pixel as the picture does, then throw the colours away. Culling now also decides whether it pays from the depth alone.
