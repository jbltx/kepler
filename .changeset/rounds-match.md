---
default: minor
---

# The rounds block can count a match, and start the next round after a pause

The rounds block has a second system, `Match`, that a game puts into its tick right after `rounds/Rounds`. With `rounds_match = [2]` on an entity, it counts the rounds that each team won in `rounds_score`, and in the attributes `RoundsWon` and `RoundsLost` that a screen can show. The team that reaches that number wins the match: its units get `MatchWonEffect`, the others `MatchLostEffect`, and the next round starts a new match from zero. With `rounds_pause = [180]`, the next round starts by itself 180 ticks after the end of one, and `RoundsRestart` still works. A game without `Match` in its tick plays as before, with the same state hashes.
