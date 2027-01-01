---
default: minor
---

# The runtime steps the bodies and regions of a project's scenes

A project can give placements rigid bodies in `[[bodies]]` of `project.toml`. The runtime builds them and the regions of its scenes, and steps them each tick: UGAS, the physics, the regions, then the block systems. A region applies its effects through UGAS to who enters, and takes them back from who leaves. The project's `tick` can name `ugas`, `physics` and `regions` to put them elsewhere.
