---
default: patch
---

# A masked material casts a shadow only where it shows, and flat normals follow morph targets

A figure whose alpha mode is a mask now cuts the same holes in its shadow as in the picture: its picture, the alpha of its vertex colors and its opacity all count. A leaf no longer casts the shadow of its whole quad.

A glTF mesh without normals gets flat normals. When morph targets move it, `Model::skin` now makes the normals of the morphed faces, instead of blending a normal change per target. `Part` has a new field, `flat`, that says the normals were made that way.
