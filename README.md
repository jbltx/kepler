# Kepler

A deterministic game engine in Rust, built so that agents can author, play, replay and question a game.

The same build, content, seed and inputs give the same state hash at every tick, on every platform. Rendering, audio and the editor only observe that simulation.

Status: M2 in progress. The arena demo is playable natively and in a browser.

## Build

You need [rustup](https://rustup.rs). It installs the pinned toolchain on first use.

```bash
cargo xtask gate
```

## Play

A pile of boxes, balls and capsules falls on a floor. `--help` lists the options and keys.

```bash
cargo run --release -p kepler-player
```

A project plays in a browser with WebGPU, such as Chrome or Safari 26. This builds the page, cooks the project and serves both on <http://localhost:8114>. It needs [Node](https://nodejs.org) 18 or newer, and installs `wasm-bindgen` into `~/.cache/kepler` on first use.

```bash
cargo xtask tools && node apps/player/web/run.mjs serve games/playground
```

With `?bodies=300` the page plays the pile. `cargo xtask tools && node apps/player/web/run.mjs check games/playground games/playground/tests/keys.json` compares the state of the page and the window after each tick, without a graphics card.

## Read next

- [Architecture](docs/architecture.md)
- [Plan and milestones](docs/plan.md)
- [Guide for agents](AGENTS.md)
- [Decisions](docs/decisions)

## License

[Apache-2.0](LICENSE-APACHE). See [NOTICE](NOTICE).
