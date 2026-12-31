---
default: minor
---

# A player that joins a server moves its own hero at once

The native and web players run the game ahead of the server's snapshots with the person's own inputs. The hero moves on the frame after the key, also at 150 ms of lag, rather than after the whole round trip. Each snapshot confirms the prediction, or the player restores it and runs its own inputs again, and the hero then moves back a step a frame. The other characters are not predicted: they are shown slightly in the past, on the way between the server's two newest snapshots, so a move that the server refuses never shows on them. A player that watches still shows only the server's snapshots. `kepler-client` now exports `Offset`, `Delayed` and `snapshot_hash`, for a client that runs its own prediction. A `Show` says where its characters are with `places`.
