---
default: patch
---

# Agents read a long text file in parts

`read` gives a string larger than one reply in parts. The reply says where the rest starts, and `from` reads it from there.
