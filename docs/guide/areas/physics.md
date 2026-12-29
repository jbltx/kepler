---
title: Physics
order: 2
section: areas
---

# Physics

`kepler-physics` runs rigid bodies, joints and characters on [Jolt](https://github.com/jrouwe/JoltPhysics) 5.7, built with its cross-platform determinism option. The same scene gives the same hashes natively and in wasm.

## Bodies

A `Body` has a `Shape` and a `Motion`: static or dynamic.

| Shape | |
|---|---|
| `Box { half }` | Half its size on each axis |
| `Sphere { radius }` | |
| `Capsule { half, radius }` | Along Y. `half` is half the length of the straight part |
| `Terrain(Heights)` | A height field, only for static bodies |

`Physics::add_body` gives an entity a body, `add_joint` joins two with a cone and a twist limit, as a ragdoll needs, and `add_character` gives it a character that walks along the ground.

## Snapshots

`Physics` is a part of the world, so snapshots and state hashes hold all of it: poses, sleep, and the contact and joint forces that the next tick starts from. A restore works at any tick, across bodies created or removed since, and in another process.

## Queries

`Physics::cast_ray`, `cast_shape` and `overlap` ask what is where. `kepler-spatial` builds on them:

- **Regions**, such as a pit of lava, say who enters, stays and leaves. They are a part of the world too, since who was inside decides who enters next.
- `overlap_sphere`, `overlap_cone` and `line_of_sight` find who is near, in a cone or in sight, as UGAS perception asks.
