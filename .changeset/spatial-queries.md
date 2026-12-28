---
default: minor
---

# Physics can say what is where

`Physics::cast_ray`, `Physics::cast_shape` and `Physics::overlap` find bodies and characters. Hits come nearest first, and at the same distance the lowest entity first. Overlaps come in the order of entities. Input that makes no sense is an error.
