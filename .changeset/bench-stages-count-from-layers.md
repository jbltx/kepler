---
default: patch
---

# The render bench counts each post stage from the scene in layers

Any post stage makes the scene draw into the layers that post effects read, which costs the scene more than the frame alone, most with area lights. `--bench` now measures that as `<sample>/layers`, and counts each stage from it, so a stage's time no longer holds the scene's.
