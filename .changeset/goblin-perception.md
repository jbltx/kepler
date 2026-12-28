---
default: minor
---

# Goblins see who stands in front of them

Every 5 ticks a goblin looks at the hostiles within `SightRange`, at most `SightHalfAngle` from where it faces, and in sight (UGAS §17.5). It gets a `PerceivingEffect`, and so the tag `State.Perceiving`, for each one it sees. The numbers come from the controller `GoblinBehavior`. `Arena::aware_of` names whom a goblin sees.
