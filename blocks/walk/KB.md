# Walk

The block brings one system, `Walk`. A player walks a unit with two axis actions, `WalkForward` and `WalkRight`, at the speed of the unit's attribute `WalkSpeed`. The player is the one who controls the unit, by a role's `controls` in `project.toml`, or the one that the game writes into `walk_driver`. Each tick it sets the velocity of the unit's body along the ground, and keeps how fast the body falls. When the player sends nothing, or 0, the unit stops.

## Use it

1. Add the block, and put `walk/Walk` into `tick` of `project.toml`.
   Its crate, `systems/walk`, is a member of the project's Cargo workspace, as for the chase block.
2. Give the controller of each unit that a player may walk the attribute set `WalkAttributeSet`, and the unit a dynamic body in `bodies`.
3. Give the role of that player the input action set `Walking`, so that it may send the block's actions, and bind them to keys or a stick in the project's input.
4. Name the unit in the role's `controls`. The player who holds the role's seat walks it, as their input and camera go to it. In a project where no role `controls` anything, the placement's `playerIndex` says who.
5. Optional: to give a unit to another player than the one who controls it, write that player into its component `walk_driver`: `[player]`, from 0 in the order the players joined. Remove it to give the unit back.

## What a player sends

One tick's actions. A player who holds a key sends it each tick. An action that it doesn't send is 0.

| Action | Value |
|---|---|
| `WalkForward` | ahead, from -1 to 1. -1 walks back |
| `WalkRight` | to the right, from -1 to 1. -1 walks to the left |

A value beyond -1 to 1 counts as -1 or 1. Both at once walk no faster than one: a way longer than 1 walks at `WalkSpeed`, a shorter one slower.

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `walk_driver` | the game, optional | `[player]`: who walks the unit, instead of the player who controls it |
| `walk_facing` | the game, optional | `[x, z]`: the way ahead on the ground, of any length. Without it, or at length 0, ahead is along -Z, and the right along +X. The right is always that of ahead, with Y up |

A game whose camera turns writes the way the camera looks into `walk_facing`, so that forward walks into the picture.

## Change it

| What | Where |
|---|---|
| How fast a unit walks, in metres per second | `WalkSpeed` in `entities/walk_attribute_set.yaml`, or an effect on that attribute. From 0 to 500: beyond counts as the nearest |
| Which attribute says how fast | `SPEED` in `systems/walk/src/walk.rs`, in the project's own copy of the block. Then give each unit's controller that attribute, and add the block `--without entities/walk_attribute_set.yaml` if the set isn't needed |

## Good to know

- The block writes only the velocity of the body, along X and Z. It writes no component, and doesn't turn the body: the game shows which way the unit walks, such as from the velocity.
- It doesn't look at tags.
- A unit that a player controls walks only if it has `WalkSpeed`: a role may control units of other kinds too. A unit that nobody controls walks only with a `walk_driver`.
- It leaves a unit alone, also its velocity, if nobody walks it. A player who sends no actions yet walks nothing. A `walk_driver` that is no player who sends actions, or no whole number, walks nothing, even where a player controls the unit.
- Who controls a unit follows the seats: when a player leaves the role, the unit stops being walked, and a player who takes the seat walks it. A rollback or a restored save takes the seats back with the world.
- Another system that sets the velocity of the same body, such as the minds block, wins if it runs later in `tick`. Give a unit to one at a time.
- A body that spins keeps its spin when it stops: the SDK can't set an angular velocity yet (#996). A sphere then rolls on a little. A box or a capsule doesn't.
- Physics refuses a body faster than 500 m/s, fall included. A unit that walks fast while it falls keeps its fall, and walks a little slower: its speed along the ground is what is left.
- A unit without a body fails the system.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`, with `walk_driver`: a player walks the strider forward at its speed and it stops when released; right walks along +X and both at once walk no faster than one; `walk_facing` turns the way ahead; the speed follows an effect on `WalkSpeed`; a unit nobody walks is left alone; and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed`.

## If the game has these already

Two documents can't have the same name. If the game already has input actions `WalkForward` or `WalkRight`, add the block with `--without entities/walk_actions.yaml`: the block then reads the game's actions. If it has an attribute `WalkSpeed` in another set, add it `--without entities/walk_attribute_set.yaml`.
