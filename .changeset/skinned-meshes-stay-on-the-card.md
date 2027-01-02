---
default: minor
---

# Skinned meshes stay on the graphics card, and many of them no longer crash the player

The renderer sends a skinned mesh once. Each frame sends only the joint matrices and the morph weights, and the card adds the morph targets too: `Skin` has a new field, `morphs`. Arena with 50 characters takes 3.4 ms a frame on an M1 Max, down from 54 ms.

A frame with more than one buffer may hold uses several. What doesn't fit at all is left out, and `Renderer::complete` says which limit it met.
