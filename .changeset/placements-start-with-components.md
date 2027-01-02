---
default: minor
---

# A placement starts with the component values that the project gives it

`[[starts]]` in `project.toml` names a scene, one of its placements and the numbers of each component, such as `components = { motion_pace = [2.5] }`. The runtime writes them before the first tick, so a block's systems read them as any other component, and a project needs no Rust to set up its units. It refuses a component that no system of the project's blocks declares, a resource, a number that isn't finite, and a placement that isn't there, each with its place in the file.
