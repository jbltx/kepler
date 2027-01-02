# Playground

A neutral project that plays: no genre, no game rules. A floor, a ball that the player rolls with the
axes `MoveX` and `MoveZ`, and three balls that roll toward it. Each time one reaches it, the HUD's
counter goes up and that ball goes back 10 m.

Everything is data in this folder, as [projects](../../docs/guide/concepts/projects.md) say. The
logic is the block [`seek`](blocks/seek/KB.md), whose crate `kepler play` cooks when it runs.

```bash
cargo run -p kepler-player -- games/playground
cargo run -p kepler -- play games/playground
cargo run -p kepler -- play games/playground --script games/playground/playtests/drive.json
cargo test -p kepler-playground
```

In the window, W, A, S and D drive the ball and Q and E turn the camera: `input/keys.yaml` binds them.
The camera turns with the whole rotation of the ball, so it turns as the ball rolls, until a camera
can turn with the heading only (#994).

`tests/` plays each playtest in `playtests/` headless through `kepler-runtime`, checks where the
balls went, and that the block gives the same state hashes cooked to wasm as native.

The player shows the HUD and follows with the camera rig. It draws each body with the model of
`figures.toml`, in the clip of its animation state of `states.toml`: a body that moves gives the sign
`moving`. It plays the sounds of `sounds.toml`, each from where its cue happened: a knock from the
seeker that reached the ball. `caught.wav` isn't there yet, so the placeholder plays.
