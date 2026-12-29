---
default: patch
---

# Capsules hide tags at any scale, and any number of tags draw

`Thing::blocks` now tests capsules the same way whether a scene is in metres or millimetres. Before, short lines near a small capsule could miss it. `Painter::paint_tags` also draws more than 65,536 tags without panicking.
