---
default: patch
---

# The lava's own document has its cue

`lava_burn_effect.yaml` of the arena now has the cue `GameplayCue.Lava.Burn`, and the arena registers that tag. UGAS sends it when somebody starts to burn, at each burn, and when they leave the lava. The player no longer makes up this cue itself, so it hears and shows what the documents say. Each burn now also flashes on whoever burns. The state hash of the arena changes, because cues are events in the world.
