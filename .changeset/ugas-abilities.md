---
default: minor
---

# Abilities that run

`kepler-ugas` can now cast a fireball. An ability checks its tags, cooldown, cost, range and target, pays, and then runs its tasks over several ticks. It can apply effects to other entities, block or cancel other abilities, and clean up when it is cancelled. Entities have a team, and an `Anchor` that says where they are. A snapshot taken in the middle of a cast goes on the same way.

To update: `Definitions::abilities` now holds an `AbilityDef` for each ability instead of its name. An ability that the content doesn't have, or that can't work, isn't granted: `Content::warnings` names it. `ControllerDef` has a new field, `team`.
