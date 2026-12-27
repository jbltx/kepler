# Kepler

A deterministic game engine in Rust, built so that agents can author, play, replay and question a game.

The same build, content, seed and inputs give the same state hash at every tick, on every platform. Rendering, audio and the editor only observe that simulation.

Status: foundation (M0). Nothing is playable yet. The old C++ engine is at the tag [`legacy-cpp`](https://github.com/jbltx/kepler/tree/legacy-cpp).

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

The same in a browser with WebGPU, such as Chrome or Safari 26. This builds the page and serves it on <http://localhost:8114>. It needs [Node](https://nodejs.org) 18 or newer, and installs `wasm-bindgen` into `~/.cache/kepler` on first use.

```bash
cargo xtask tools && node apps/player/web/run.mjs
```

`node apps/player/web/run.mjs check` compares the state of both after each tick, without a graphics card.

## Read next

- [Architecture](docs/architecture.md)
- [Plan and milestones](docs/plan.md)
- [Guide for agents](AGENTS.md)
- [Decisions](docs/decisions)

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
