---
default: minor
---

# Branch a run, and compare two

`kepler replay branch <replay> @<tick> --script <file>` goes on from a tick with the scene of another script (`--scene`) or with other steps (`--steps`), and records that as a new replay. It starts from the nearest snapshot. The new replay says which run it left, at which tick and with which content.

`kepler replay diff <a> <b>` finds the first tick whose states differ. With `--script` it also shows the components, attributes and active effects that differ there, with both values. All `kepler replay` commands take `--json`.

In `kepler-replay`, a `Fork` holds a tick of a run and starts any number of runs from it. The replay format is now 2, so replays of format 1 are refused: record them again.
