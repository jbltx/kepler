---
default: minor
---

# A block brings models, pictures and sounds

A block can add `.glb` models, `.png` and `.jpg` pictures in `models/` and `textures/`, and `.wav` and `.ogg` sounds in `sounds/`. Their bytes are checked against their kind, and the copy in `blocks/<name>/` keeps them, under the hash of `origin.json`. As with texts, a block never replaces such a file of the game, also one whose name differs only in case. `kepler block update` takes a changed file of bytes from the side that changed it, and says when both did: `--mine` or `--theirs` settles it. A hub refuses a block with bytes: add it with `kepler block` in the game's folder.

`Block::from_parts` and `Game::with_bytes` take such files in memory. `Plan::bytes`, `Edit::Bytes` and `Conflict::bytes` are new, so a `match` on `Edit` needs one more arm.
