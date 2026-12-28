---
default: minor
---

# Screens are laid out and drawn

- `kepler-ui`: `Painter` places the nodes of a screen with taffy (flexbox), lays out its texts with glyph_brush in Ubuntu Light, and gives quads. The root of a screen fills the frame.
- `kepler-render`: `Overlay` draws those quads over the picture: boxes and bars of one color, and glyphs from an atlas of one channel.
