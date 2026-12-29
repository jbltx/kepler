---
default: patch
---

# Particles on the graphics card drop the same requests as the CPU

When a burst asks for more particles than there are free places, the graphics card now counts every drop, also those beyond the capacity. The particles that get a place are the same ones as in the seeded CPU run, whatever order the card runs its threads in.
