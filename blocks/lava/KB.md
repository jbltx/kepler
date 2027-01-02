# Lava

The block puts one region into the scene: `LavaPit`, a sphere around (0, 0, 10) with a radius of 4 m. Whoever is inside loses 5 Health at once and then 5 each second. It stops when they leave.

## Change it

| What | Where |
|---|---|
| Place and size | `LavaPit` in `regions` of the scene |
| Damage | `value` in `entities/lava_burn_effect.yaml`. It is negative |
| How it looks | `models/lava.glb`, which `figures.toml` stretches over `LavaPit` |
| Time between two burns | `period` in `entities/lava_burn_effect.yaml` |

For more lava, copy the region and give it another `name`, and copy the figure for it.

After such a change, change the numbers in `playtests/walk-into-lava.json` too.

## Good to know

- Who is inside has the tags `State.Debuff.Burning` and `Zone.Hazard.Fire`.
- The position of a character counts, not its size.
- Two regions that overlap burn twice.

## The playtest

`walk-into-lava.json` expects a scene where `player-1` starts at (0, 0, 0) with 100 Health and walks at 5 m/s. `Key.S` goes towards the lava and `Key.W` away from it. In another scene, change the names and numbers.

## If the game has these tags already

Two registries can't have the same tag. Add the block with `--without entities/lava_tags.yaml`, and register the tags that are missing in the registry of the game.
