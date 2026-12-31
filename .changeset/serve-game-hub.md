---
default: minor
---

# `kepler serve-game --hub` lets the hub's sessions drive goblins

With `--hub`, `kepler serve-game` hosts the hub of the project, with the run as its stage. Its player sessions drive the goblins with decisions and words, as with `kepler play arena --hub`. Each goes into the run at a tick, so the replay has it and every client sees it in its snapshots. Players still can't send them. `--project`, `--listen`, `--cert`, `--key` and `--shared-address` work as for `kepler play arena --hub`.
