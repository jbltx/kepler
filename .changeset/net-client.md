---
default: minor
---

# A client that predicts its own character

The new `kepler-client` crate runs the game ahead of the server with the player's own inputs, so the character answers at once. It sends each input with its tick and keeps the hash of each tick it predicted. When the server's snapshot of a tick has another hash, it loads the snapshot and runs its inputs since again, so an input the server refused leaves no trace. The character is then shown moving to where it is, a few centimetres a frame at most, rather than jumping there.
