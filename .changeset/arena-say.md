---
default: minor
---

# A driven character can say words

A session that drives a character in arena can send `{"say": "Who goes there?"}`. The words show for four seconds and change nothing that the character does. They are inputs of the journal, so a replay shows them at the same ticks. `Actor::says` gives them to whoever draws the game, as text.
