---
default: minor
---

# Block systems read attributes and tags, and apply effects

A system's `Tick` has `attribute`, `base_attribute`, `tag_count`, `has_tag`, `apply_effect`, `remove_effect`, `grant_tag` and `revoke_tag`, by name. It needs to declare nothing for them. They go through the UGAS runtime, as a region's effects do, so prediction, cues and replays see them. A tag that a system grants is one that an effect of the game grants. An effect, attribute or tag that the game lacks fails with an error that names the system.
