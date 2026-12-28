---
default: minor
---

# In arena, who has no Health left goes down as a ragdoll

When Health reaches 0, arena applies the effect that grants `State.Dead`, and the body falls as a ragdoll of eleven parts with joints. Who is down can't walk or cast, leaves the lava, and no fireball finds it: the next one hits the other goblin.

- The files `games/arena/entities/rounds_*` are arena's own documents. The rest of `entities/` stays UGAS's copy. `DeadEffect` is the first.
- `Actor::is_down` says who is down. Its `position` is then the pelvis, and `Arena::ragdoll` gives the shape and place of each part.
- The playtest `rounds-goblin-goes-down.json` casts four fireballs: three put goblin-1 down, and the fourth hits goblin-2.
