---
default: patch
---

# A joined player starts each new round fresh, and a key held through Enter keeps walking

A player that follows a server (`kepler-player --join`) now forgets the last round when a snapshot shows a new one, as a player that runs the game itself already did. The hero no longer starts the round in the pose it ended the last one in, and the sound of a win or a loss plays in every round. A key held while Enter starts a new round now moves the hero in that round at once, without a new press.
