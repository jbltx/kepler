---
default: patch
---

# The native player no longer slows down over a long run on macOS

The window's title stays "Kepler", or "Kepler (paused)". The status, tick, state hash and frame time now show in a line at the bottom left of the picture. On macOS, a new title 4 times a second leaked memory, and the frame time grew with it.
