---
default: minor
---

# A role names its camera, and each seat sees its own entity

In `project.toml`, a role may name the camera of `cameras.toml` that its seats look through: `camera = "behind"`. Without one it gets the first camera, as before, and who only watches gets the first too. A camera's `follow` may be `"own"`: the entity of the seat that looks through it. `own/...` in a screen is that entity too, and no longer the first that the role controls, so two seats of one role each see their own entity and its values. `Runtime::seat_entity` says which entity a seat controls. A role that names a camera the project lacks is an error that names the file and the entry.
