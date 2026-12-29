---
default: minor
---

# A server that runs the game for its clients

The new `kepler-server` crate runs a game at a fixed tick on its clients' inputs. It takes each input within a window around its tick, refuses what isn't in the game's action set or what the game's rules don't let that player send, and sends each client its snapshot as a delta against the last one that client kept. A client that joins late gets the whole snapshot first. The run is recorded, so the server's replay gives its hashes again.
