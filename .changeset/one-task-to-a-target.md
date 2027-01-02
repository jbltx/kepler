---
default: major
---

# One task applies an effect to a target, with or without tags

`kepler_ugas::content::Task::ApplyEffectToTagged` is gone. `Task::ApplyEffectToTarget` has its fields `require` and `exclude`: empty lists select a target as before. Documents don't change.
