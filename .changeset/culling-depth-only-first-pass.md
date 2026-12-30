---
default: patch
---

# Culling's first pass draws only the depth

With culling on, the first pass of the scene writes no colour and shades no pixel, except where a mask cuts holes. It used to shade each pixel as the picture does, then throw the colours away. Culling now also decides whether it pays from the depth alone.

The pyramid of depth that culling tests against is now one compute pass, which reads the depth once, instead of nine passes in a row. Where the card has timestamps, culling judges whether it paid by the time its passes took, and rests where they cost more than the triangles they hid.

Until the card said that culling pays, it tries one frame and waits for the answer, instead of culling every frame until the answer comes. Each try that doesn't pay doubles the rest after it, from 120 frames up to 3840.

Culling is now off by default: `Culling::Off` is `Culling::default()`, and `Renderer::new` starts with it. Call `Renderer::set_culling(Culling::Auto)` to opt in. On an M1 Max, `Auto` still made the street of the render samples slower than drawing it in one pass (#755). The street's culling switch starts off, and `--bench` measures `street/all, culling on` next to it.
