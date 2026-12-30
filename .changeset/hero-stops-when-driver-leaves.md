---
default: patch
---

# The hero of `kepler serve-game` stops when its driver leaves

Before, it walked on the way its driver last pushed it, also with nobody left. The server now lets go of the keys of a driver that leaves, and records that in the replay. `Host::input` gives the game an input of the host's own.
