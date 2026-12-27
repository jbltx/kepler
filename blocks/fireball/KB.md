# Fireball

The controller that gets this block casts with the input action `Fire`. The ball hits the nearest hostile controller within 20 m, half a second later. Who is hostile follows from `team` in the scene.

## Change it

| What | Where |
|---|---|
| Damage at each level | `points` in `entities/damage_by_level_curve.yaml` |
| Mana that it costs | `value` in `entities/mana_cost_effect.yaml`. It is negative |
| Cooldown | `duration` in `entities/fireball_cooldown_effect.yaml` |
| Cast time | the `WaitDelay` task in `entities/fireball_ability.yaml` |
| Range | `maxRange` in `entities/fireball_ability.yaml` |
| Mana at the start, and the most | `entities/spellcasting_attribute_set.yaml` |

After such a change, change the numbers in `playtests/cast-fireball.json` too.

## Good to know

- `Mana` doesn't come back by itself. Four casts empty it.
- The caster needs the tag `State.CanCast`, which the block gives it. `State.Silenced`, `State.Stunned`, `State.Disarmed.Magic` and `State.Dead` stop a cast.
- A target without `Health` takes no damage.
- The animation and the flying ball are only names yet. They change nothing in the simulation.

## The playtest

`cast-fireball.json` expects a scene with these placements: `player-1`, who has the fireball and 100 Health, a hostile `goblin-1` with 60 Health as the nearest target, and `goblin-2` with 100 Health. It casts with `Mouse.LeftButton`. In another scene, change the names and numbers.

## If the game has these tags already

Two registries can't have the same tag. Add the block with `--without entities/fireball_tags.yaml`, and register the tags that are missing in the registry of the game.
