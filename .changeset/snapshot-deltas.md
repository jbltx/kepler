---
default: minor
---

# Snapshot deltas for client and server

The new crate `kepler-delta` sends a client the newest snapshot as a delta against the last one it acknowledged, compressed with deflate. The client rebuilds the exact bytes of `World::save`, and `World::load` checks them against the server's hash. Arena's rounds take about 400 bytes per tick at 150 ms and 2% loss, against 4.4 KB for a full snapshot.
