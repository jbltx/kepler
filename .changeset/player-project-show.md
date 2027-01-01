---
default: minor
---

# The player shows any project through the runtime

A project show in the player starts a project through `kepler-runtime`. It draws the project's bodies where physics has them, and the camera follows what the first role controls. Its screens name each resource that a block system declares by its own name, such as `{seek_caught}`, and `session.resets`. They also read the flags `session.outcome` and `session.outcome.mine`. The outcome a system sets is the round's result. `kepler-player <project folder>` doesn't open it yet.
