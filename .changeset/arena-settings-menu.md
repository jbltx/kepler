---
default: minor
---

# Arena has a settings menu that switches the quality preset while it runs

G opens it. Up, Down and Enter, or a click, pick one of the presets of `render/presets.toml` that run on the platform, and the renderer runs it from the next frame on, with no restart. The next start keeps the choice. `kepler_ui::Painter::texts` gives the box of each text of a screen, so a game can tell which text a click is on.
