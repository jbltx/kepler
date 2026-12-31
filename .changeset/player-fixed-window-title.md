---
default: patch
---

# The native player no longer slows down over a long run on macOS

The window's title stays "Kepler", or "Kepler (paused)". The status, tick, state hash and frame time now show in a line at the bottom left of the picture. On macOS, a new title 4 times a second leaked memory, and the frame time grew with it.

The overlay asks the graphics card for less each frame. `Overlay::write_atlas` now takes `&mut self` and sends the glyphs of a frame together, as one rectangle. The quads and the frame size go up only when they change. A new `Batch` draws several overlays with one submit, and the player's HUD uses it. `Overlay::made` counts what an overlay asked the card for.
