---
default: minor
---

# Effects read curves, grant abilities, roll dice and follow each other

In `kepler-ugas`, a magnitude or a duration can read a curve at the level of the application. An effect can grant abilities while it lasts, remove other effects by tag, and apply more effects when it expires. It can also run your own calculations, which draw from a random stream that is saved with the world.

`Content::new` takes `Definitions` now, and `add_controller` takes a seed. `Magnitude::Unresolved` is gone: name a curve instead. Granted abilities are only listed. They can't be activated yet.
