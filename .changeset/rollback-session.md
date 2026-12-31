---
default: minor
---

# A rollback session for peer-to-peer games

The new crate `kepler-rollback` runs one peer's copy of a game that peers play without a server. It guesses the inputs of the others, keeps a snapshot of each tick, and when a real input differs from the guess, loads that tick and runs again to the present within the frame. Local inputs go a few ticks ahead, and `advance` says how many ticks it ran again. Peers send each other inputs only, again until acknowledged.
