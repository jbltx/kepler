---
default: minor
---

# Players can change their keys

The new crate `kepler-input` keeps the remaps of one local player beside the `InputMapping` documents (UGAS §11.8). `Mapper::remap_binding` changes a key in every binding of the action that the player may change, refuses with the first reason that applies and then changes nothing, and reports or swaps the actions that already use the new key. `save_mappings` and `load_mappings` keep the remaps in a text of their own, never in the save of a game. The simulation still gets the same actions, so no state hash changes.
