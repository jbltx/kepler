---
default: minor
---

# `kepler serve-game <project>` runs any project, and an agent joins it with `kepler play <project> --join`

Players take seats of the project's roles, which say who sends which actions. An agent senses the entities that its role controls and sends the project's own actions. The server's replay checks against the agent's hashes with `kepler replay check --project`.
