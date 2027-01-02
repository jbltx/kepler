---
default: major
---

# `kepler play` checks a project's playtests

`kepler play <project>` plays each playtest of the project's `playtests/` folder and says which passed. A playtest takes `expect` steps: a failed one names the file, the step, the tick, the value it wanted and the value there, and the exit code is 1. Players sit in the project's roles as a server seats people who join, in `kepler play` and in the hub's playtests alike, so both give the same state hashes. `observe` prints the state hash.

`kepler-hub` has the trait `Instances`, for what an `expect` reads of a game, and the function `unmet`, which checks one as the hub does. This breaks a `Game` of your own: move its `has`, `attribute` and `tag` to an `impl Instances`.

The steps of a playtest add up to the nearest tick everywhere, with `kepler_hub::Clock`. The hub rounded each `advance` alone, so a script with lengths between two ticks may run fewer or more ticks there than before.
