---
default: minor
---

# Health bars, names and speech bubbles in the world

`kepler_ui::Tag` shows what a screen shows at a point of the world, such as above a character's head. `Painter::paint_tags` keeps it on its point as the camera moves. `Edges` hides it off the frame or keeps it on the edge, and `Occlusion` hides or fades it behind a `Thing`. `Thing::blocks` says whether a thing stands between two points. A tag's texts are drawn as they are, never as values or markup.

In arena, goblins show their names, and a character that a session drives shows its words in a bubble above it, natively and on the web. Speech actions take only the form `{"say": "..."}`.
