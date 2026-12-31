---
default: minor
---

# Rollback peers find a desync, and `kepler replay compare` names the system

Peers of a rollback session now send each other the state hash of every 10th confirmed tick
(`Config::check`). `Session::desync` and `Advance::desync` say where two peers part. Each session
keeps a `Journal` of its confirmed ticks, and with `Config::systems` the hash after each system
(`Pads::tick_each`). Save each peer's journal on a desync, and `kepler replay compare <a> <b>`
names the first tick and the first system whose state differs.
