---
default: minor
---

# Agents play the game before they merge

An agent gives the hub a script, and gets back what happened: whether each `expect` was right, what `observe` saw, and the state hash. Use the tool `playtest` of `kepler mcp`, or `kepler hub playtest <scene>`. In a workspace, it plays the changes that nobody else sees yet. For now the game has to be the arena, with its documents as JSON in `entities/`.

The game runs in a process of its own, which keeps the loaded documents for the next playtest. A crash or an endless game doesn't stop the hub. An equal playtest on equal documents gives the stored result.

In `kepler-hub`, `Server::start` takes the program that plays, and a game implements `Load`, `World` and `Game`.
