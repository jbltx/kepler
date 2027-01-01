---
default: minor
---

# A pressed input action activates the abilities granted with it

Before UGAS ticks, the runtime activates the abilities granted with the `inputId` of each action a
player sends, on the entities that the player's role `controls`. `Runtime::seat` gives a player
their role, in the world, so snapshots keep it. In a project where no role `controls` anything, on
the entity of the placement with that player's `playerIndex`. `OnPressed` (the
default) runs at the press, `OnReleased` at the release, and `WhileHeld` at each tick the action is
on. An action is on while its value isn't 0. `OnTap` and `OnDoubleTap` activate nothing yet.
