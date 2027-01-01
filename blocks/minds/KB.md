# Minds

The block brings one system, `Mind`. A player drives a unit by decisions: walk a way, chase one that the unit perceives, or stand. A decision holds for two seconds (120 ticks). Without a new one by then, the unit does what it does by itself again. The player can also make the unit say a line, for four seconds.

The player may be a person with a pad or a session outside, such as a language model. Decisions are input actions, so a replay has them at their tick and needs nobody to decide again.

It works with the chase block: a chase decision writes `chase_targets`, and the chase walks. A walk or a stand takes the unit from the chase while it holds.

## Use it

1. Add the block, and put `minds/Mind` into `tick` of `project.toml`, before `chase/Chase` and after whatever writes `chase_targets`, such as a perception.
   Its crate, `systems/minds`, is a member of the project's Cargo workspace, as for the chase block.
2. Give the controller of each unit that may be driven the attribute set `MindAttributeSet`, and the unit a dynamic body in `bodies`.
3. Give a role the input action set `Minding`, so that its player may send the block's actions.
4. Write who drives a unit into its component `mind_driver`: `[player]`, from 0 in the order the players joined. Remove it to take the unit back.

## What a driver sends

One tick's actions. An action that it doesn't send is 0, and 0 decides nothing new.

| Action | Value |
|---|---|
| `MindDecide` | 1 walks, 2 chases, 3 stands |
| `MindWalkX`, `MindWalkZ` | with 1: the way along X and Z of the world, each from -1 to 1. Longer than 1 walks as fast as 1 |
| `MindTarget` | with 2: whom to chase, as an entity number. Only one that the unit perceives now, and that is alive |
| `MindSay` | a line, from 1. -1 ends the line that shows |

A decision that the unit can't take, such as a way outside -1 to 1 or a target that it doesn't perceive, changes nothing. A new decision replaces the one that holds, and holds two seconds from then.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `mind_driver` | the game | `[player]`: who drives the unit |
| `mind_decision` | the block | `[kind, a, b, left]`: the decision that holds. For a walk, the way in `a` and `b`; for a chase, the target in `a`. `left` is how many more ticks it holds. Gone when none holds |
| `mind_says` | the block | `[line, left]`: the line that shows, and for how many more ticks |
| `mind_kept` | the block | `[had, entity, …]`: what `chase_targets` held before the decision took the unit, or was written there since. `had` is 0 if it held nothing |
| `chase_targets` | the block too, while a decision holds | a chase: `[target, -1]`. The chase skips -1, as it is no entity; it tells the block's own write apart from a perception's. A walk or a stand: nothing |
| `chase_facing` | the block too, on a walk | `[x, z]`, of length one: the way it walks |

The line is a number, because an action is a number. The game holds the words, such as in a table of its screens, and shows the line above the unit while `mind_says` has it.

## Good to know

- When a decision ends, the unit gets back what `mind_kept` holds as its `chase_targets`, and stands until the chase moves it.
- A decision ends at once if the unit or its target gets the tag `State.Dead`, or if the unit loses its `mind_driver`.
- Only what `chase_targets` holds says whom a unit perceives. While a decision holds, that is what `mind_kept` holds: each tick, before a decision changes or ends, anything in `chase_targets` but the block's own write goes into `mind_kept`, also a removal, and also a list of only the target of the chase.
- A perception that sees nobody writes `[]`, not a removal. To the chase block, a removal means that somebody else drives the agent, and during a walk or a stand the block removes `chase_targets` itself, so a removal then changes nothing. `[]` always counts: the unit may chase nobody it perceived before, and gets `[]` back.
- A walk sets the velocity of the body along X and Z, with `MindSpeed`, and keeps how fast it falls. A stand sets it to 0 along X and Z.
- A `mind_driver` that is no player who sends actions drives nothing.
- Change how fast a driven unit walks with `MindSpeed` in `entities/mind_attribute_set.yaml`, or with an effect on that attribute.

## The tests

`blocks/testbed` copies the block and the chase block into a small project of its own and plays them through `kepler-runtime`: a player walks, chases and stands a walker, the chase gets back what it had, decisions that can't be taken change nothing, lines show and end, and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed`.

## If the game has these actions already

The block needs the tag `State.Dead` from the game or another block, such as chase. Two documents can't have the same name. If the game already has input actions with these names, add the block with `--without entities/mind_actions.yaml`: the block then reads the game's actions.
