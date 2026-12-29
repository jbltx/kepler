---
default: patch
---

# The `block` tool conflicts only with changes to what it uses

The edit that adds a block through the hub now reads only the files it writes and the lists it inserts into. A change elsewhere in the game, also in the same document, no longer conflicts with it.

The hub refuses to read a block when one of its files goes away during the read, so the agent can try again. Before, that file came back empty. A `readBlock` request whose registry has a `#` or is in `.kepler` no longer parses.
