---
default: minor
---

# Arena runs without a window

`games/arena` is the first game: a hero who walks, two goblins, a fireball and lava that burns, all from UGAS documents. `kepler-arena` runs it tick by tick, with physics and UGAS in one world, and all three UGAS playtests of the arena pass. It loads its documents from a folder or from memory, maps keys to actions, and works with snapshots and `kepler-replay`.

- `kepler-spatial`: `Region::contains` tells whether a point is in a region.
- `kepler-ugas`: `apply_from_world` applies an effect that has no instigator, such as that of a region. `save::capture_without` leaves effects out of a save document.
