---
default: minor
---

# A seeded network simulator for datagrams and streams

`kepler-netsim` puts a network between two endpoints that delays, jitters, loses, reorders and duplicates what they send. Every impairment draws from a seed, so a failing run runs again the same way. It carries datagrams, and reliable messages on streams as WebTransport does, behind the `Transport` trait that the real transport will implement too. It has no clock: time is a number the caller moves forward.
