---
default: minor
---

# Screens of a game from documents

The new crate `kepler-ui` reads a screen, such as `ui/hud.json`: boxes, texts and bars. A text shows values, such as `"Health {health}"`, and a node can show only while a flag holds, such as `"when": "won"`. The game names the values and flags it has, and a document that names another is refused, with the place of each problem.
