---
default: minor
---

# A window that plays physics

`cargo run -p kepler-player` opens a window where a pile of boxes, balls and capsules falls on a floor. Turn the camera with the mouse, pause with Space, step with N, start again with R and throw a ball with B. `--frames 90 --screenshot pile.png` plays without a window and writes a picture. The new crate `kepler-render` draws a list of things from a camera, with a sun and shadows.
