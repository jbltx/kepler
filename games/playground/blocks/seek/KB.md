# Seek

Two systems that move bodies, for a project with physics.

- `Drive` moves each body whose `Seat` is n with the actions `MoveX` and `MoveZ` of the n-th player who joined, at its `Speed`, along the ground. It keeps the body's speed up and down, so it still falls.
- `Seek` moves each body whose `Seeks` is 1 toward the nearest body with a `Seat`, at its `Speed`. When one comes within 1.5 m of it, the resource `seek_caught` goes up by one, and the seeker goes back 10 m, away from the body it reached. The seeker gets `SeekCaughtEffect` then, whose cue `GameplayCue.Seek.Caught` a sound table can play from where the seeker is.

## Use it

1. Add the block's `entities` folder to the project's documents (`seek_attribute_set.yaml` and `seek_caught_effect.yaml`), and `SeekSet` to the controller of each body that the systems look at.
2. Give each placement its `Seat`, `Seeks` and `Speed` with `attributeOverrides`.
3. Put `seek/Drive` and `seek/Seek` in the project's `tick`, and the crate's `Cargo.toml` as the block's `code`.

## Change it

| What | Where |
|---|---|
| How near counts as reached | `REACH` in `systems/seek/src/seek.rs` |
| How far a seeker goes back | `BACK` in `systems/seek/src/seek.rs` |
| How far the systems look for bodies | `FAR` in `systems/seek/src/lib.rs` |

## Good to know

- Every body within `FAR` of the origin needs `SeekSet`, also a static floor: an entity without the attribute is an error.
- A driven body keeps the last speed that the player gave it until the next tick's physics. With no input, it stops on the ground.
