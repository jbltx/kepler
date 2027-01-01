---
default: minor
---

# A pressed input action activates the abilities granted with it

Before UGAS ticks, the runtime activates the abilities granted with the `inputId` of each action a
player sends, on the entity of the placement with that player's `playerIndex`. `OnPressed` (the
default) runs at the press, `OnReleased` at the release, and `WhileHeld` at each tick the action is
on. An action is on while its value isn't 0. `OnTap` and `OnDoubleTap` activate nothing yet.
