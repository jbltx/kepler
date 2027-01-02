# Hits

A move (see the moves block) can carry shapes: spheres and boxes that go along with its unit and touch others while the move is active. Each other unit that a shape touches takes an effect of the game once for each move, and a push. What the effect does is the game's: damage, a heal, a hold, a crate that moves or a door that opens.

The block brings one system, `Hits`. Each tick, it takes every unit that has `MovePart.Active` and a `HitSet` above 0, places the shapes of that set around it, and finds whom they touch. It finds every hit of the tick first, then applies them: two units that hit each other in one tick both take it, whatever the order of the players.

## Use it

1. Add the block and the moves block. Put `hits/Hits` into `tick` of `project.toml`, right before `moves/Moves`: a hit whose effect grants `MoveStop` then ends the move of the one hit in the same tick.
   Its crate, `systems/hits`, is a member of the project's Cargo workspace, as for the chase block.
2. Give `HitsAttributeSet` to the controller of each unit that carries shapes, and write its shapes in `hits_spheres` or `hits_boxes`, such as in its `[[starts]]` entry.
3. Write `hits_target` for each entity that can be hit: `[]`, or `[0]` for one that a push doesn't move, such as a static body.
4. In each move that hits, apply an effect of the game that overrides `HitSet`, and `HitPush` if it pushes, and remove it where the move ends, as below.
5. Write the effects of each set: `Hit<set>Effect` and `Hit<set>GuardedEffect`, such as `Hit1Effect` and `Hit1GuardedEffect`.

A unit that carries a sphere of 0.5 m, 1 m ahead, for set 1, and a box in front of it for set 2:

```toml
[[starts]]
scene = "Field"
placement = "unit-1"
components = { hits_spheres = [1, 0, 0, 1, 0.5], hits_boxes = [2, 0, 0, 0.8, 0.6, 0.4, 0.2], hits_target = [] }
```

A move that carries set 1, with the moves block's `Swing`:

```yaml
kind: GameplayEffect
name: SwingHits
durationPolicy: Infinite
modifiers:
  - attribute: HitSet
    operation: Override
    magnitude: { type: ScalableFloat, value: 1.0 }
  - attribute: HitPush
    operation: Override
    magnitude: { type: ScalableFloat, value: 2.0 }  # metres per second
---
kind: GameplayAbility
name: Swing
# ... as in the moves block's KB.md, with these two tasks around its parts:
tasks:
  - type: ApplyEffectToOwner
    params: { effectClass: SwingHits }
  # ... the wind-up, the active part and the recovery
  - type: RemoveEffectFromOwner
    params: { effectClass: SwingHits }
```

What set 1 does to the one it hits, held for 12 ticks, and what it does to one that guards:

```yaml
kind: GameplayEffect
name: Hit1Effect
durationPolicy: HasDuration
duration: { type: ScalableFloat, value: 0.2 }  # 12 ticks, as the moves block counts them
grantedTags: [MoveStop]
modifiers:
  - attribute: Health
    operation: Add
    magnitude: { type: ScalableFloat, value: -10.0 }
---
kind: GameplayEffect
name: Hit1GuardedEffect
durationPolicy: HasDuration
duration: { type: ScalableFloat, value: 0.066667 }  # 4 ticks
grantedTags: [MoveStop]
```

## The parts

| Part | Who writes it | Holds |
|---|---|---|
| `hits_spheres` | the game | `[set, x, y, z, radius]` for each sphere, one after the other. `[x, y, z]` is in the unit's own frame, so that `[0, 0, 1]` is 1 m ahead: a placement without a rotation faces +Z. The block only reads it |
| `hits_boxes` | the game | `[set, x, y, z, half x, half y, half z]` for each box, placed as a sphere and turned as the unit is. The block only reads it |
| `hits_target` | the game | `[]`: the entity can be hit. `[0]`: it can be hit, and a push doesn't move it. The block only reads it |
| `hits_done` | the block | `[set, entity, ...]`: the set of the unit's move, and whom it hit in it. Gone when the move isn't active |
| `HitsAttributeSet` | the block, in `entities/hits.yaml` | `HitSet`: which shapes touch, and which effects they apply, 0 for none. `HitPush`: how fast a hit pushes, in metres per second, ahead of the unit along the ground. Below 0 it pulls |
| `HitGuard` | the block, in the same file | A unit with it takes `Hit<set>GuardedEffect`, not `Hit<set>Effect`. The game's effects grant it |
| `Hit<set>Effect`, `Hit<set>GuardedEffect` | the game | What a hit of the set does |

## A guard

A guard is the game's. The block reads only the tag `HitGuard` of the one hit, in the tick of the hit. Grant it with an effect of the game, such as one that a move applies in its parts, or that a system applies while a player holds an input. A guard that covers only the front, or that breaks, is a rule of the game: it grants or removes `HitGuard` by its own systems. The push is the same with or without a guard.

## A hold

A hit holds the one it hits with `MoveStop` of the moves block, granted by the game's `Hit<set>Effect` for as long as it lasts, as above. It holds in the tick of the hit, then for the effect's duration: 0.1 s holds that tick and 6 more. Its move ends in the tick of the hit, if `Moves` runs after `Hits`, and no move starts while it holds. A set whose hit should hold nobody leaves `MoveStop` out.

An effect may also override the `HitSet` of the one it hits to 0: its shapes touch no more while it holds. Two units that hit each other in one tick still both take it.

## Once for each move

The block keeps whom each unit hit in `hits_done`, and forgets them in the first tick in which the unit's move isn't active, or has another set. So a move with a wind-up or a recovery hits each one once, and the next move hits them again. A move that is only active, and that follows the same move without a tick between, counts as the same one. Give it a tick of recovery.

The same goes for a move that cuts another one short: if it is active in its first tick, with the same set, it counts as the one it ended. Give it a tick of wind-up, or a set of its own.

## Good to know

- A shape touches bodies: an entity without a body is never hit, and neither is the unit itself.
- An entity with `hits_target` needs a controller, which takes the effects.
- Whom a shape touches comes from physics, as the tick found it. A push changes the velocity, which physics uses in the next tick.
- A unit that faces right up or down pushes nobody: no way along the ground is ahead of it.
- Pushes from several units that hit one entity in one tick add up, up to the 500 m/s that physics takes.
- A system that sets the velocity of a unit each tick, such as the walk block's, overrides the push in its next run.
- A push of a body that physics doesn't move, such as a static one, fails the system: give it `hits_target = [0]`.
- A `HitSet` that isn't a whole number of 0 or more, a shape component whose length isn't a whole number of shapes, or a size of 0 or less fails the system with an error that says what to write.
- A unit whose controller lacks `HitsAttributeSet`, or a set without its two effects, fails the system at its first active move.
- The block keeps nothing outside the world: a snapshot, a rollback and wasm see all of it.

## The tests

`blocks/testbed` copies the block into a small project of its own and plays it through `kepler-runtime`: a sphere ahead hits the one in front once for each move, and not the floor or the unit itself; a sphere and a box turn with their unit; one that guards takes the guarded effect; a push moves the one hit ahead, several add up and one above 500 m/s is shortened; a hit holds with `MoveStop` in its tick and 6 more; two units that hit each other in one tick both take it, in either order; a wrong `HitSet` or shape fails the system; a snapshot goes on the same, also in a new runtime; and the copy of the block, cooked to wasm, gives the same state hashes as native code. Run them with `cargo test -p kepler-blocks-testbed --test hits`.

## If the game has these already

Two registries can't have the same tag, and two documents can't have the same name. If the game has `HitGuard` or `HitsAttributeSet`, add the block with `--without entities/hits.yaml`, and write its own: the system needs the tag `HitGuard` and the attributes `HitSet` and `HitPush`.
