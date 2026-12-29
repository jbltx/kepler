---
default: minor
---

# A client and a server talk through `kepler-wire`

The new crate `kepler-wire` holds the messages between a client and a server: joining, inputs with their tick, acknowledgements, snapshot deltas and a clock sync. `Server` and `Client` do no I/O and read no clock, so they run over any `Transport`, such as the network simulator of `kepler-netsim`.
