# Reach

The block brings one system, `Reach`. Each tick, every agent that is within reach of somebody tries its `ReachAbility` on them. Whom an agent reaches comes from the chase block's `chase_reached`.

The ability's documents decide the rest: the wind-up, the range, the cooldown, the tags that block it, and what the target takes. UGAS checks them, as for an ability that a player's input starts. One that can't start now, such as one that is cooling down, is tried again at the next tick.

## Use it

1. Add the block, and the chase block, which writes `chase_reached`. Put `reach/Reach` into `tick` of `project.toml`, right after `chase/Chase`.
   Its crate, `systems/reach`, is a member of the project's Cargo workspace, as for the chase block.
2. Grant `ReachAbility` to the controller of each agent that acts on whom it reaches. An agent without it reaches, and does nothing.
3. Write the effect `ReachEffect`: what the target takes, such as damage, a heal or a tag. The block has none, since only the game knows.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `chase_reached` | the chase block | `[entity]`: whom the agent is within reach of. The block only reads it |
| `ReachAbility` | the block, in `entities/reach_ability.yaml` | waits, then applies `ReachEffect` to the target |
| `ReachCooldown` | the block, in the same file | grants `Cooldown.Reach` while the ability cools down |
| `ReachEffect` | the game | what the target takes |

## Change it

| What | Where |
|---|---|
| The wind-up, in seconds: 0.4 | `duration` of `WaitDelay` in `entities/reach_ability.yaml` |
| How near the target must still be when the wind-up ends, in metres: 2 | `maxRange` of `ApplyEffectToTarget`, in the same place. Keep it above the chase's `ChaseReach` |
| How long until the next try can start, from the start: 1.9 s | `ReachCooldown`, in the same place |
| What blocks it | `activationBlockedTags` of `ReachAbility`. `State.Dead` by default |
| Whom it may hit | add `affiliation` to `ApplyEffectToTarget`, such as `Hostile` |
| Tags the agent has while it acts, for an animation or a sound | `abilityTags` and `activationOwnedTags` of `ReachAbility` |

## Good to know

- The cooldown starts when the ability starts, so keep it longer than the wind-up: else a second try starts while the first winds up.
- The block tries at every tick while the agent reaches somebody. It keeps nothing of its own, so a snapshot holds all of it.
- A dead agent tries nothing: `State.Dead` blocks the ability, and the chase block reaches nobody for it either.
- A number in `chase_reached` that is no entity is skipped, as is an agent that reaches itself.
- A game without `ReachAbility` fails the system, at the first agent that reaches somebody.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: a reacher chases a mark, which takes the testbed's `ReachEffect` after the wind-up and once more after the cooldown; a walker without the ability only reaches; a dead reacher tries nothing; and the copy of the block, cooked to wasm in the project's own workspace, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed --test reach`.

## If the game has these already

Two registries can't have the same tag, and two documents can't have the same name. If the game has `Cooldown.Reach` or one of the documents, add the block with `--without entities/reach_ability.yaml`, and write a `ReachAbility` of its own: the block needs only that name.
