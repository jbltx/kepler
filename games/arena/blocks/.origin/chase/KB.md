# Chase

The block brings one system, `Chase`. Each tick, every agent that perceives somebody walks towards the nearest one of them along the ground, faces them, and stops when it is `ChaseReach` away. An agent that perceives nobody stands.

It doesn't decide whom an agent perceives. Something else writes that: a perception block, a decision that a session gives, or a system of the game.

## Use it

1. Add the block, and put `chase/Chase` into `tick` of `project.toml`. The runtime's defaults run it after the physics.
   Its crate, `systems/chase`, is a member of the project's Cargo workspace. That workspace gives `kepler-sdk` in `[workspace.dependencies]` and has a `[workspace.lints]` table. The crate needs nothing else from it.
2. Give the controller of each agent that chases the attribute set `ChaseAttributeSet`.
3. Give each agent and each one it may chase a dynamic body in `bodies`.
4. Write whom each agent perceives into its component `chase_targets`.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `chase_targets` | the game, or another block | `[entity, …]`: whom the agent perceives, each entity as a number |
| `chase_facing` | the block | `[x, z]`, of length one: where the agent last turned to |
| `chase_reached` | the block | `[entity]`: whom the agent is within reach of. Gone while it reaches nobody |

An agent without `chase_targets` is left alone: the block neither moves nor stops it. So a game can take an agent over by removing the component, and give it back by writing it again.

`chase_reached` is where an attack, a greeting or a pickup starts. The block only walks: another system reads `chase_reached` and acts, such as the reach block's.

## Change it

| What | Where |
|---|---|
| How fast an agent walks, in m/s | `ChaseSpeed` in `entities/chase_attribute_set.yaml`, or an effect on that attribute |
| How near it comes, in metres along the ground | `ChaseReach`, in the same place |

Both are attributes, so each controller, level or effect can change them.

## Good to know

- Of all it perceives, an agent walks to the nearest one. Of two as near, to the lower entity.
- Whom it stands right under or on it reaches, and it keeps the way it last faced.
- Whoever has the tag `State.Dead` neither chases nor is chased. A dead agent stands.
- The agent walks by setting the velocity of its body along X and Z, and keeps how fast it falls. It stops a little inside its reach, and never walks past whom it chases. A `ChaseReach` below 0 counts as 0. With 0 it walks up to them, but the rounding of the physics may keep it from ever reaching them: give it a millimetre or more.
- A number in `chase_targets` that is no entity is skipped. An entity there without a body or a controller fails the system for that tick.
- An agent whose controller lacks `ChaseAttributeSet` fails the system too.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: walkers walk to the nearest mark, stop within reach, skip the dead, and the copy of the block, cooked to wasm in the project's own workspace, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed`.

## If the game has these tags already

Two registries can't have the same tag. Add the block with `--without entities/chase_tags.yaml`, and register the tags that are missing in the registry of the game.
