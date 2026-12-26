# Kepler

A deterministic game engine in Rust, built so that agents can author, play, replay and question a game.

The same build, content, seed and inputs give the same state hash at every tick, on every platform. Rendering, audio and the editor only observe that simulation.

Status: foundation (M0). Nothing is playable yet. The old C++ engine is at the tag [`legacy-cpp`](https://github.com/jbltx/kepler/tree/legacy-cpp).

## Build

You need [rustup](https://rustup.rs). It installs the pinned toolchain on first use.

```bash
cargo xtask gate
```

## Read next

- [Architecture](docs/architecture.md)
- [Plan and milestones](docs/plan.md)
- [Guide for agents](AGENTS.md)
- [Decisions](docs/decisions)

## License

[MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.
