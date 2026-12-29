---
default: patch
---

# A joined player's keys keep working

A player that joins `kepler serve-game`, such as the web player with `?join=`, now reads the server's tick from its snapshots and sends each input far enough ahead for the round trip and the jitter. Before, the inputs fell further behind the server's tick and it dropped them as too late. The server no longer rushes many missed ticks at once: past 3 ticks it gives them up and says so. A player that watches is told so, and sends no inputs.
