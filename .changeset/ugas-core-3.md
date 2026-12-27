---
default: minor
---

# Save documents for gameplay state

`kepler-ugas` has a new module, `save`. It writes the attributes, effects and abilities of an entity as a portable UGAS save document and loads them again, in the same world or another. It can also move a document forward by the time that a player was away. The caller reads and writes the file.

To update: the attributes of a `ControllerDef` are now in named sets, `attribute_sets`. `Definitions` has two new lists, `abilities` and `inputs`, with the names that documents need.
