---
default: minor
---

# In arena, the hero stands up again while it has lives left

When the hero goes down, it loses a life. If it has one left, it stands up again after a few seconds at the scene's spawn point with `Spawn.Player`, with full Health and Mana, as at the start. Its ragdoll goes. The goblins stay down.

- The rules are the Base Values of the controller `Round` in `games/arena/entities/rounds_rules.yaml`: `Lives` (2) and `RespawnSeconds` (3). No scene places it. Agents can change them like any document.
- The playtest `rounds-hero-respawns.json` burns the hero down in the lava, and it stands up and casts again.
