---
default: minor
---

# `kepler serve-game --lag <ms> --loss <percent>` plays over a simulated slow network

The server delays what it sends and receives, and drops datagrams, through `kepler-netsim`. When it stops, it lets the last tick reach each player first.
