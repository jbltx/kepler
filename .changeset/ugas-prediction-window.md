---
default: minor
---

# A prediction has a window, and the journal has one record per step

`kepler_ugas::prediction` follows UGAS §13.8.2 and §13.8.5. Call `step` before each simulated step of the client, and `elapse` when only its local clock moves, with the local monotonic time in milliseconds. While the client predicts, each step is a record of the journal, with the requests predicted after it. The window runs from the oldest record: at `Limits::max_frames` steps (16) or `Limits::max_millis` (250 ms), the speculation is discarded, the owner shows the confirmed state, and the client predicts nothing until the next update. A frame predicts at most `Limits::max_actions` nodes (8); a request that doesn't fit goes to the authority unpredicted, with `Declined::ActionBound`.

An `Update` names the client frame of its State in `checkpoint`: the steps after it are replayed, and `Reconciled::Applied` lists them. An update with `complete_history: false` installs its State with no speculation, returns `Reconciled::Resynchronized`, and the client predicts nothing until the next one.
