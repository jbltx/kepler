---
default: minor
---

# UGAS documents run in the engine

`load_folder` in `kepler-content` turns a folder of UGAS documents into a `Game`: the `Definitions` that `kepler-ugas` runs, and each scene as plain data with its placements, regions and spawn points. The arena sample of UGAS casts its fireball this way.

It checks the names that documents use of each other. A wrong one is reported with its file, its place and often a suggestion. What the engine can't do yet is an error that names the document and the field. What changes nothing in the simulation yet, such as `replicationMode`, is a note.

A game whose controllers and placements need more than 256 MiB of copies of its attribute sets is refused.

`Document` now also says which text it comes from.
