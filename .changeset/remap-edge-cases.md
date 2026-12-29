---
default: patch
---

# Remaps keep locked conflicts, held keys and saved files right

- A conflict in `Report` mode says an action can't give up an input if any of its bindings is locked, not only its first.
- In arena, a key that was down when a binding got it waits only for that binding. A repeat of the key no longer ends the wait: only going up does.
- In the player, a remap or reset that can't be written changes nothing.
- `Controls::load` checks the typed remaps, so a remap written as a JSON array can't bind a reserved input or a forbidden device.
