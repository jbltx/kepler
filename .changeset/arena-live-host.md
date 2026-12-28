---
default: minor
---

# Play arena live in a browser while Claude drives a goblin

`kepler play arena --hub` runs arena in real time and hosts the hub with arena as its stage, so player sessions can `drive`, `sense` and `act`. It serves the web player on 127.0.0.1:8114, where `?live` plays the hero over a WebSocket. The host owns the run: the page sends keys, follows the host's ticks and stops if a state hash differs. `--bind` opens it to other machines. Ctrl+C or `--ticks` ends the run and writes a replay that plays without host, page or session. `docs/characters.md` has the steps of demo 3.
