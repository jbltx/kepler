---
default: patch
---

# A server that runs for days keeps its memory flat

`kepler_server::Host` kept every tick's hash and input of the run until `finish`, so its memory
grew with each tick. It now keeps the last `Config::keep` ticks, at least, a minute by default:
the replay starts at a snapshot, its origin. `Recorder::keep` does the same for any run, and
`kepler serve-game --keep <n>` sets it, with 0 for the whole run.
