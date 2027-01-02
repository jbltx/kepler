---
default: minor
---

# A server gives seats and holds actions through the run's inputs

`kepler_runtime::Input` is a player's actions or a seat, and `Runtime::apply` takes either. The server of a project gives each seat with a role to the run as such an input, so its replay gives the same seats again. A player who leaves gives the seat back as one, and the next to ask may take it. It also gives the run, before each tick, the last actions of each player that still plays: a player sends its actions only when they change. Players still send plain `Actions` as JSON. A change is never lost to its tick: with the new `kepler_server::Config::holds`, an input that comes too late, too early or one too many for its tick still goes in, and the newest wins.
