---
default: major
---

# The `kepler` CLI and the editor hold no game

`kepler serve-game` and `kepler play --join` take only a project: its roles say who sends which actions. `serve-game` without a project, its `--hub`, and the join options `--as` and `--documents` are gone, as is `play --game arena --documents`. `kepler-editor` no longer opens a replay of one game; it shows its own pile until runs of any project have a view.
