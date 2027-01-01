---
default: minor
---

# A block system tries an ability of an entity on a target

`Tick::try_ability(entity, "Strike", target)` tries an ability that the entity was granted, by its name, on a target, through the UGAS runtime: costs, cooldowns, tags, range and wind-ups apply as for a player's input. It says whether the ability started. An ability that the game lacks fails the system with an error that names it.
