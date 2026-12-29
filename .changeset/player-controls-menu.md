---
default: minor
---

# Arena's player has a controls menu, built only on the public input API

`kepler-player --controls` prints arena's controls menu, with the keys of the last run and a prompt for each, such as `Fire Weapon: Left Click`. The menu chooses an action and a slot, listens for the next input with Enter, cancels with Escape or after 5 seconds, unbinds with Backspace, resets an action with R, and says which other action has the new key too. Each change is kept for the next run, and the game plays with it.

A replay is the same whatever keys the player chose: a fight played with other keys gives the same actions and the same state hash at every tick.
