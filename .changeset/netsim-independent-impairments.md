---
default: patch
---

# The network simulator's loss and duplicates no longer shift other packets

Turning loss or duplicates on in `kepler-netsim` used to change the jitter and reordering of the
packets that still arrived, so a run looked different as soon as one impairment changed. Now every
datagram draws the same numbers whatever happens to it, and copies draw from streams of their own.
A packet that arrives in both runs arrives at the same time.
