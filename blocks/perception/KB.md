# Perception

The block brings one system, `Perception`. Every five ticks (83 ms), each observer looks: at those of another side within `SightRange`, at most `SightHalfAngle` degrees from where it faces, and in sight. It holds one `PerceivingEffect` for each one it sees, and so the tag `State.Perceiving` once for each. When it no longer sees one, it loses that one's effect, and keeps the others.

It writes whom each observer sees into `chase_targets` too, so the chase block walks it towards them.

## Use it

1. Add the block, and put `perception/Perception` into `tick` of `project.toml`, before `minds/Mind` and `chase/Chase` if the project has them.
   Its crate, `systems/perception`, is a member of the project's Cargo workspace, as for the chase block.
2. Give the controller of each observer the attribute set `PerceptionAttributeSet`.
3. Give each observer, and each one it may see, a body in `bodies` and a controller.
4. Write the side of each one that sees or is seen into `perception_side`, and where each observer looks into `perception_facing`.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `perception_side` | the game | `[side]`: any number. An observer sees only those with another side. Who has none is never seen |
| `perception_facing` | the game | `[x, z]`: where the observer looks, along the ground. It makes an entity with a side an observer |
| `chase_facing` | the chase block | `[x, z]`: where the agent last turned to. When an observer has it, it looks there and not along `perception_facing` |
| `perception_seen` | the block | `[entity, …]`: whom the observer sees, the lowest first |
| `perception_handles` | the block | `[handle, …]`: the instance of `PerceivingEffect` for each one in `perception_seen`, in the same order |
| `chase_targets` | the block too | each look writes `perception_seen` there, also `[]` |
| `perception_clock` | the block | a resource: `[n]`, the ticks since the start, modulo 5 |

Observers don't all look at the same tick: each when the clock plus its entity's number is a multiple of 5. Between two looks, what the block wrote stays.

## Change it

| What | Where |
|---|---|
| How far an observer sees, in metres, up to 1000 | `SightRange` in `entities/perception_attribute_set.yaml`, or an effect on that attribute. Below 0.001 sees nobody |
| How wide, in degrees from where it faces | `SightHalfAngle`, in the same place. 180 sees all around |
| What seeing somebody does | `PerceivingEffect` in `entities/perception_effect.yaml`: add modifiers, or more tags |

## Good to know

- Whoever has the tag `State.Dead` sees nobody and is seen by nobody. A dead observer loses its effects at its next look.
- The cone is in three dimensions: it starts at the centre of the observer's body and points along `[x, 0, z]`. A body is in it by its centre.
- In sight means that a ray from the centre of the observer's body meets the other's body before any other body. Any body hides: a wall, and also somebody else in between.
- Who loses `perception_facing` or `perception_side` is no observer any more: on the next tick it loses all its effects, `perception_seen` and `perception_handles`, and its `chase_targets` becomes `[]`.
- An observer that `PerceivingEffect` refuses, such as by a tag that blocks it, isn't aware of that one: it isn't in `perception_seen`.
- Keep `PerceivingEffect` `Infinite`, without stacking, and let only the block remove it. The block removes each instance by its handle, and a handle that went already fails the system for that tick.
- An entity with a side but without a controller or a body fails the system when an observer sees it.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: a watcher sees those of another side ahead, not those to the side, behind a wall, of its own side or dead; it keeps one effect for each and loses them one by one; it looks once in five ticks; and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed`.

## If the game has these already

The block needs the tag `State.Dead` from the game or another block, such as chase. Two registries can't have the same tag, and two documents can't have the same name. If the game already has `State.Perceiving` or `PerceivingEffect`, add the block with `--without entities/perception_effect.yaml`, and keep the rules above for the game's effect.
