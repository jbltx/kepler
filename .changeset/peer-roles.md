---
default: patch
---

# A role refuses actions peer to peer as on a server

`Runtime::pads` now applies the project's roles by the rule of `Seats::allows`: a pad with an action that the player's role may not send counts as an empty one, and so does any pad of a player without a role. Who holds which role is in the world, as `Runtime::seat` gave it, so every peer decides the same, also after a rollback or a restore. Give every peer the same seats, with `Runtime::seat`, before the first tick. A project without roles takes every pad, as before.

A project with roles now holds the seats in its world even where no role `controls` an entity, so its state hashes change.
