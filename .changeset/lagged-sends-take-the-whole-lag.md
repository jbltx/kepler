---
default: patch
---

# `serve-game --lag` delays each message by the whole lag

A message that the server sent some time after the simulated network last moved, such as after a slow tick, arrived that much earlier than the lag said. Each send now reads the server's clock.
