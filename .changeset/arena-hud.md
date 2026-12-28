---
default: minor
---

# Arena has a HUD, natively and in a browser

The player draws arena's screens over the picture: Health, Mana and the fireball at the top left, "Victory!" or "Defeat" in the middle, and the keys with K. They are the documents `games/arena/ui/*.json`, so an agent can change them like any other.

- `kepler-arena`: `SCREENS` holds the files of `ui/`, as `DOCUMENTS` holds those of `entities/`.
- `kepler-render`: `Gpu::noop`, behind the feature `noop`, is a device that draws nothing. Tests of other crates run their calls to wgpu with it on a machine without a graphics card.
