# Moves

A move is an action that takes time, such as a swing, a throw, a tool or a dodge: it winds up, is active, then recovers. Each move is a UGAS ability of the game. UGAS already does most of it:

- `WaitDelay` tasks time the parts, exact to the tick (see Ticks below).
- The effects that a move applies to its unit in each part give the unit that part's tags.
- `inputId` of the grant says which input action starts the move.
- `blockAbilitiesWithTags` keeps a unit to one move at a time, and `activationBlockedTags` keeps a move from starting.
- A snapshot, a rollback and wasm see all of it, since UGAS keeps its abilities in the world.

The block adds what UGAS lacks: a tag that ends a move that runs. Its one system, `Moves`, tries `MoveStopAbility` on each unit with `moves_unit` that has `MoveStop` while it does a move. That ability cancels every ability with a tag below `Move`, and UGAS takes back the effects of the parts as it cancels the move.

## Use it

1. Add the block, and put `moves/Moves` into `tick` of `project.toml`, after the systems that apply `MoveStop`.
   Its crate, `systems/moves`, is a member of the project's Cargo workspace, as for the chase block.
2. Write each move as an ability, as below, and grant it to the controller of each unit that does it. An `inputId` on the grant starts it with that input action.
3. Grant `MoveStopAbility` to the controller of each unit whose moves a tag can stop, and write `moves_unit` for that unit, such as `components = { moves_unit = [] }` in its `[[starts]]` entry.
4. Give `MoveStop` to every effect that ends a move and keeps the next one from starting, such as a stun of the game.

A move of 5 ticks of wind-up, 3 active and 10 of recovery:

```yaml
kind: TagRegistry
tags:
  - tag: Move.Swing
    description: The unit swings
    allowMultiple: false
---
kind: GameplayAbility
name: Swing
abilityTags: [Move.Swing]          # below Move: one move at a time, and MoveStop ends it
activationOwnedTags: [Move.Swing]  # the unit has it while it does the move
blockAbilitiesWithTags: [Move]
activationBlockedTags: [MoveStop]
tasks:
  - type: ApplyEffectToOwner
    params: { effectClass: MoveWindUpEffect }
  - type: WaitDelay
    params: { duration: 0.083334 }  # 5 ticks
  - type: RemoveEffectFromOwner
    params: { effectClass: MoveWindUpEffect }
  - type: ApplyEffectToOwner
    params: { effectClass: MoveActiveEffect }
  - type: WaitDelay
    params: { duration: 0.05 }      # 3 ticks
  - type: RemoveEffectFromOwner
    params: { effectClass: MoveActiveEffect }
  - type: ApplyEffectToOwner
    params: { effectClass: MoveRecoveryEffect }
  - type: WaitDelay
    params: { duration: 0.166667 }  # 10 ticks
  - type: RemoveEffectFromOwner
    params: { effectClass: MoveRecoveryEffect }
```

More tags in a part, such as one that a guard or a dodge checks: apply an effect of the game that grants them next to the part's effect, and remove it in the same place. A part that the move doesn't have, such as no wind-up, leaves out its three tasks. What the move does to others, such as damage, comes from other blocks or from `ApplyEffectToTarget` tasks.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `Move` | the block, in `entities/moves.yaml` | The root of the tags of the moves. Each move has one of its own below it, as its ability tag and as the tag its unit owns |
| `MovePart.WindUp`, `MovePart.Active`, `MovePart.Recovery` | the block, in the same file | The part that the unit's move is in |
| `MoveWindUpEffect`, `MoveActiveEffect`, `MoveRecoveryEffect` | the block, in the same file | Infinite effects that grant the tag of a part. A move applies and removes them |
| `MoveStop` | the block, in the same file | A unit with it does no move. The game's effects grant it |
| `MoveStopAbility` | the block, in the same file | Cancels the abilities with a tag below `Move`. The system tries it |
| `moves_unit` | the game | Any value, also `[]`: the unit's moves stop at `MoveStop`. The block only reads it |
| The moves | the game | Abilities, as above |

## Read it

Other blocks, the animation table and a HUD read tags:

- Which move: the unit's tag below `Move`, such as `Move.Swing`. `{ tags = ["Move.Swing"] }` or `{ runs = "Swing" }` in the animation table's `when`.
- Which part: `MovePart.WindUp`, `MovePart.Active` or `MovePart.Recovery`. A system asks `tick.has_tag(unit, "MovePart.Active")`.
- One move from the next, such as for an effect that lands once per move: the block gives moves no number. Take a move as new when its tag below `Move` changes, or when `MovePart.Active` comes back after a tick without it. A move that has a wind-up or a recovery is never active in two ticks in a row with the one before.

The block keeps nothing of its own: UGAS holds the move, its parts and its time.

## Ticks

UGAS counts time in seconds, exact to 1/6,000,000,000 s, and the runtime ticks 60 times a second. Write the ticks of a part divided by 60, rounded up at the sixth decimal:

| Ticks | `duration` |
|---|---|
| 1 | 0.016667 |
| 2 | 0.033334 |
| 3 | 0.05 |
| 4 | 0.066667 |
| 5 | 0.083334 |
| 6 | 0.1 |
| 7 | 0.116667 |
| 8 | 0.133334 |
| 9 | 0.15 |
| 10 | 0.166667 |
| 12 | 0.2 |
| 15 | 0.25 |
| 20 | 0.333334 |
| 30 | 0.5 |

Never round down: 0.083333 is a little less than 5 ticks, and the part then ends in its fifth tick, so it lasts 4.

A move starts between two ticks: a player's input before UGAS runs, a system's `try_ability` after it. Each part is then seen in exactly its number of ticks, the first part from the tick after the start. A system that starts a move also sees it in the rest of its own tick, and so do the systems after it.

## Good to know

- The block tries `MoveStopAbility` only while the unit has a tag below `Move`. A move without one, in `activationOwnedTags`, is never stopped.
- `MoveStop` ends the move in the tick the unit got it, if `Moves` runs after whatever applied it. Else in the next tick.
- A unit with `moves_unit`, `MoveStop` and a move, whose controller lacks `MoveStopAbility`, fails the system with an error that says to grant it.
- A move that `MoveStop` cancels runs none of its tasks that are left, except its `RemoveEffectFromOwner`s: UGAS runs those, so the unit loses the tags of the part it was in.
- A move may cancel another one, such as a dodge out of a recovery: add `cancelAbilitiesWithTags: [Move.Swing]` to it, and leave `blockAbilitiesWithTags` of `Swing` without that move's tag. It then starts in the same tick.
- A move can have a cooldown and a cost, as any ability.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: the first player's press starts a move, whose parts hold 5, 3 and 10 ticks with their tags; a unit does one move at a time; `MoveStop` ends the move in its tick, no press starts one while it holds, and a unit without `moves_unit` keeps its move; a unit whose controller lacks `MoveStopAbility` fails the system; a move goes on the same after a snapshot is loaded, also in a new runtime; and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed --test moves`.

## If the game has these already

Two registries can't have the same tag, and two documents can't have the same name. If the game has `Move`, one of the `MovePart` tags, `MoveStop` or one of the documents, add the block with `--without entities/moves.yaml`, and write its own: the system needs the tags `Move` and `MoveStop` and the ability `MoveStopAbility`, which cancels the abilities with a tag below `Move`.
