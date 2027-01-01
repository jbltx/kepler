# Playground

A neutral project that plays: no genre, no game rules. A floor, a ball that the player rolls with the
axes `MoveX` and `MoveZ`, and three balls that roll toward it. Each time one reaches it, the HUD's
counter goes up and that ball goes back 10 m.

Everything is data in this folder, as [projects](../../docs/guide/concepts/projects.md) say. The
logic is the block [`seek`](blocks/seek/KB.md), whose crate `kepler play` cooks when it runs.

```bash
cargo run -p kepler -- play games/playground --script games/playground/playtests/drive.json
cargo test -p kepler-playground
```

`tests/` plays each playtest in `playtests/` headless through `kepler-runtime`, checks where the
balls went, and that the block gives the same state hashes cooked to wasm as native.

The player doesn't read a project's screens, figure map and cameras yet. The loader checks them, and
the tests read the HUD as the player will.
