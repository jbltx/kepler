---
title: Game UI
order: 5
section: areas
---

# Game UI

`kepler-ui` draws a game's own screens, such as its HUD, from documents. A screen is a JSON document of the game, such as `ui/hud.json`, so an agent changes it through [the hub](../concepts/hub.md) like any other.

## Screens

A screen holds boxes, texts and bars. A text can show a value, such as `"Health {health}"`, and a node can show only while a flag holds, such as `"when": "won"`.

```json
{ "kind": "Screen", "name": "Hud", "root": { "text": "Health {health}" } }
```

The game says which values and flags there are, which for a project are [those of its blocks and of the person's own entity](../concepts/projects.md#screens), and `Screen::read` refuses a document that names another. Each frame the game fills the values from a snapshot, and `Screen::show` gives what to draw. Boxes are placed with flexbox, by [taffy](https://github.com/DioxusLabs/taffy), and texts are laid out by glyph_brush.

## In the world

A `Tag` shows the same kind of content at a point in the world that a camera sees, such as a name or a speech bubble above a character. It stays on the edge of the picture when its point is off it.

Nothing in `kepler-ui` writes state. The editor's own UI is egui and is separate.
