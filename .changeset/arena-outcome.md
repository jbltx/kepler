---
default: minor
---

# A round of arena can be won and lost

The round is won when everybody on another team than the hero is down, and lost when the hero is down with no life left. The hero then gets the effect that grants `Round.Won` or `Round.Lost`, from `games/arena/entities/rounds_outcome.yaml`. After that the round stays over.

- `Arena::outcome` says how the round ended, as an `Outcome`.
- The playtest `rounds-won.json` puts both goblins down: four fireballs, a new life in the lava for new Mana, and three more. `rounds-lost.json` burns the hero down twice.
