---
default: minor
---

# An agent joins a match as a player

`kepler play --join <url> --cert-hash <hash> [--as goblin-1]` plays a run of `kepler serve-game` through lines of JSON on stdin and stdout: `sense` gives what its character sees, and `act` sends the hero's or a goblin's action as an ordinary input on the wire. `kepler serve-game` lets a player play the goblin that it asks for. The replay of the run has every action, so it plays with no agent running.
