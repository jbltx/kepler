---
default: minor
---

# A runtime that runs any project as a game

`kepler-runtime` runs a loaded project with no Rust of the game's own. Each tick runs UGAS, then the systems of the project's blocks in the order of its `tick`. Its input is the values of the project's input actions for each player, it works with replays and rollback pads, and `Seats` gives players the project's roles and refuses actions their role doesn't have.
