# Lane

A unit walks along one line on the ground, to both sides, and jumps. It stays between the two ends of the line and faces another unit. It serves two units that face each other seen from the side, a side-scroller or a runner.

The block brings one system, `Lane`. Each tick, for each unit with a `lane_line`, it:

1. puts the unit back on its line, between its ends, if something moved it off,
2. turns it to face the one in its `lane_face`, unless a tag keeps it turned,
3. on the ground, walks it with the player's `LaneWalk` at its `LaneSpeed`, and jumps it with `LaneJump` to its `LaneJumpHeight`, unless a tag keeps it still.

The player is the one who controls the unit, as the SDK's `Tick::player_of` says: a role's `controls` in `project.toml`, or a placement's `playerIndex`. The unit moves by the velocity of its physics body: gravity brings it down, and bodies keep units from passing through each other. The ground is whatever body is under it.

## Use it

1. Add the block, and put `lane/Lane` into `tick` of `project.toml`, before the systems that push a unit, such as `hits/Hits`.
   Its crate, `systems/lane`, is a member of the project's Cargo workspace, as for the chase block.
2. Give the controller of each unit the attribute set `LaneAttributeSet`, and the unit a dynamic body in `bodies`, such as a box or a capsule.
3. Give the role of the player the input action set `Laning`, and bind its actions to keys or a stick in the project's input.
4. Write `lane_line` for each unit, and `lane_face` for one that faces another, such as in its `[[starts]]` entry.
5. Check the tags of the settings below: each must be a tag of the game.

Two units that face each other on one line, from x = -5 to x = 5:

```toml
[[starts]]
scene = "Field"
placement = "unit-1"
components = { lane_line = [-5, 0, 5, 0], lane_face = [2] }   # 2: the entity of unit-2
```

## What a player sends

One tick's actions. A player who holds a key sends it each tick. An action that they don't send is 0.

| Action | Value |
|---|---|
| `LaneWalk` | along the line, from -1 to 1. 1 walks to its second end, -1 to its first. Beyond counts as -1 or 1 |
| `LaneJump` | any value but 0 jumps, from the ground. Held, the unit jumps again as it lands |

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `lane_line` | the game | `[x1, z1, x2, z2]`: the two ends of the unit's line on the ground, at least 1 mm apart. The centre of the unit stays between them. The block only reads it |
| `lane_face` | the game, optional | `[entity]`: the one the unit faces, which needs a body. Itself, or none, keeps the way it faces. The block only reads it |
| `lane_facing` | the block | `[1]` while the unit faces the second end, `[-1]` the first. The game may write the first one: without it, the second. A HUD or the animation table reads it, and a game that maps "forward" to the way the unit faces |
| `LaneAttributeSet` | the block, in `entities/lane_attribute_set.yaml` | `LaneSpeed`: how fast it walks, in metres per second, 3 unless the game says otherwise. `LaneJumpHeight`: how high it jumps, in metres, 1 unless the game says otherwise |
| `LaneWalk`, `LaneJump`, `Laning` | the block, in `entities/lane_actions.yaml` | The actions, and the set for a role |

A unit faces with its own +Z, as a placement without a rotation does, along the line. The hits block's shapes, at `[0, 0, 1]`, are then ahead of it.

## The settings

Tags of the game, in `systems/lane/src/lane.rs`, in the project's own copy of the block. They name the moves block's tags, as a game with moves has them. A game without that block writes its own tags there, or none: `&[]`. A name that the game lacks fails the system.

| Setting | Tags | While the unit has one of them |
|---|---|---|
| `LEFT` | `MoveStop` | The block leaves its velocity along the line to others, such as the push of a hit, and it neither walks nor jumps |
| `STILL` | `Move`, and so every tag below it | It neither walks nor jumps: on the ground it stops |
| `TURNED` | `Move`, `MoveStop` | It keeps the way it faces |

So a unit stops when its move starts, faces the same way through it, and a hit that holds it with `MoveStop` pushes it along the line.

## Change it

| What | Where |
|---|---|
| How fast a unit walks, and how high it jumps | `entities/lane_attribute_set.yaml`, or an effect on those attributes. Each counts from 0: below is 0. A jump counts from 0.1 m, and lower is none, up to 1000 m. A walk counts up to 500 m/s |
| The attributes' names | `SPEED` and `HEIGHT` in `systems/lane/src/lane.rs`, in the project's own copy. Then add the block `--without entities/lane_attribute_set.yaml` if the set isn't needed |

## Good to know

- On the ground, the player's walk sets the unit's velocity along the line each tick: nothing sent stops it. In the air, it keeps the velocity that it had, along the line: a jump goes on the way it started.
- A unit nobody controls, or whose player sends no actions, isn't walked: its velocity along the line stays, such as one that another system gives it. It still stays on its line and faces as it should.
- The block keeps the unit upright, turned only about Y: it sets the body's turn each tick, and stops its spin.
- The unit stands on the ground while its lowest point, under its centre, is at most 5 cm above the body below it, and it doesn't rise. Two rays find it, straight down from the centre. A unit on another one stands on it.
- The jump's speed comes from the height and the engine's gravity, 9.81 m/s², in `GRAVITY`. Physics steps by ticks, which takes a few centimetres off the top.
- Physics steps before the systems: a walk moves the unit from the next tick on. The friction of the ground takes a little of each step, some 3 % on the testbed's floor.
- At an end, the unit walks no further than the end in one step.
- Bodies keep two units from passing each other on the ground. In the air, one may jump over the other. The block doesn't keep a unit from landing on another.
- Physics refuses a body faster than 500 m/s: a fall keeps its speed, and the walk gets what is left.
- A unit without a body, or with a static one, fails the system. So does a `lane_line` that isn't 4 numbers, or whose ends are less than 1 mm apart, and a `lane_face` that isn't one whole number of 0 or more. The error names the entity and what to write.
- The block keeps nothing outside the world: a snapshot, a rollback and wasm see all of it.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: a player walks a unit to both sides at its speed, and it stops when released; a unit jumps to its height, once for a held key, and neither jumps again nor steers in the air; it stays on its line and between its ends; two units don't pass each other on the ground; a unit faces the one set, unless `Move` or `MoveStop` keeps it turned; a move keeps it from walking and jumping; a push of the hits block carries it along the line while `MoveStop` holds; a unit nobody controls keeps its velocity along the line; a wrong `lane_line` or `lane_face` fails the system; it goes on the same after a rollback and a restore; the copy of the block, cooked to wasm, gives the same state hashes as native code; and the playtest holds. Run them with `cargo test -p kepler-blocks-testbed --test lane`.

## The playtest

`walk-and-jump.json` expects a scene with a placement `lane-1` with the default attributes, that player 1 controls, on a line with room on its first side: it walks there and back, then jumps. In another scene, change the names and numbers.

## If the game has these already

Two documents can't have the same name. If the game already has input actions `LaneWalk` or `LaneJump`, add the block with `--without entities/lane_actions.yaml`: the block then reads the game's actions. If it has the attributes in another set, add it `--without entities/lane_attribute_set.yaml`.
