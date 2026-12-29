---
title: Animation
order: 3
section: areas
---

# Animation

`kepler-anim` plays skinned glTF models. It belongs to the presentation: a pose never goes back into the simulation, so it can't change a state hash.

## Models and clips

A `Model` comes from a GLB file. `Model::pose` samples a clip at a time, and `Model::skin` moves the vertices with the joints of that pose.

`Clips` maps what a character does in the game to a clip of its model by name, so a new model drops in without code. What it does is a `Doing`: idle, walking, running, casting, hit or down. The picture picks the one that matters most from the character's state, and running from its speed. A model without a run clip plays its walk.

## Markers and IK

A clip can mark points of a limb:

- A `planted` marker, such as a heel, holds where it touched the floor, so feet don't slide.
- A `reach` marker moves a hand to a target that the game gives.
- A `pole` marker says which way a knee or an elbow faces.

A small two-bone IK moves the limb to hold each marker. `cargo xtask anim` measures how far each marker of each clip misses, such as a planted foot that slides.

:::note
A pose uses only `kepler-math` and `+ - * /`, so it has the same bits natively and in wasm, and a test can compare them.
:::
