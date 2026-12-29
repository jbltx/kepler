---
default: patch
---

# A client finds tick zero on a server whose clock didn't start at zero

Before the server's first tick, its welcome paired tick zero with time 0, so a client read the server clock's origin as elapsed ticks and its inputs were refused as too early. Tick zero now takes the time of the caller's clock when the host reads what arrived.
