---
default: minor
---

# Block systems ask where bodies are and what is near

A system's `Tick` has `pose`, `velocity`, `overlap_sphere`, `overlap_box`, `overlap_cone`, `cast_ray` and `sees`. It needs to declare nothing for them. The runtime answers from its physics. Asking about an entity without a body fails with "entity … has no body".
