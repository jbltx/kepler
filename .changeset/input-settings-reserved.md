---
default: patch
---

# Loaded settings and captures respect reserved inputs

`Controls::load` drops a remap to a reserved input or to a device the player may not bind, as `rebind` refuses them. A capture no longer takes a whole stick that is reserved when only one of its axes moved. The controls menu of the player shows the error when a rebind can't be saved.
