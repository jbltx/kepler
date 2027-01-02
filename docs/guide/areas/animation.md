---
title: Animation
order: 3
section: areas
---

# Animation

`kepler-anim` plays skinned glTF models. It belongs to the presentation: a pose never goes back into the simulation, so it can't change a state hash.

## Models and clips

A `Model` comes from a GLB file. `Model::pose` samples a clip at a time, and `Model::skin` moves the vertices with the joints of that pose.

`Clips` maps what a character does in the game to a clip of its model by name, so a new model drops in without code. What it does is a `Doing`, one of the states of the project's `states.toml`, read by `States::new`. The engine ships no states. Each state names its clips, whether it loops, what picks it (`when`), the state whose clip it plays when the model has none of its own (`otherwise`), and the state it follows (`after`). A state with an `after` plays once, so it can't loop, and the state after it plays once it ends. A `role` is a word for whoever plays the clips, found with `States::role`: the player plays the state with the role `walk` as fast as the character goes, picks `run` from the speed, and keeps the hips of `on-origin` on the standing origin. A `when` is a sign that the game gives by name, such as `moving`, or a test of the character: that it has a tag, that it does an ability, or that it just lost some of an attribute (`States::condition` gives it). The first state whose `when` holds wins (`States::first`), else the `rest` state. [Projects](../concepts/projects.md) has the format. Arena's table is `games/arena/states.toml`.

## Markers and IK

A clip can mark points of a limb:

- A `planted` marker, such as a heel, holds where it touched the floor, so feet don't slide.
- A `reach` marker moves a hand to a target that the game gives.
- A `pole` marker says which way a knee or an elbow faces.

A small two-bone IK moves the limb to hold each marker. `cargo xtask anim [project]` measures how far each marker of each clip of a project's models misses, such as a planted foot that slides, and fails if one is over its limit.

:::note
A pose uses only `kepler-math` and `+ - * /`, so it has the same bits natively and in wasm, and a test can compare them.
:::
