---
default: minor
---

# `kepler play` checks a project's playtests

`kepler play <project>` plays each playtest of the project's `playtests/` folder and says which passed. A playtest takes `expect` steps: a failed one names the file, the step, the tick, the value it wanted and the value there, and the exit code is 1. Players sit in the project's roles as a server seats people who join, in `kepler play` and in the hub's playtests alike, so both give the same state hashes. `observe` prints the state hash.

`kepler-hub` has the trait `Instances`, for what an `expect` reads of a game, and the function `unmet`, which checks one as the hub does. A `Game` implements `Instances` too.
