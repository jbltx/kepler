---
title: Getting started
order: 1
section: start
---

# Getting started

Kepler is a deterministic game engine in Rust. The same build, content, seed and inputs give the same state hash at every tick, on every platform. Agents and people author a game, play it, replay it and ask it questions with the same commands.

## Install

You need [rustup](https://rustup.rs). It installs the toolchain that the repository pins on first use.

```bash
git clone https://github.com/jbltx/kepler
cd kepler
cargo install --locked --path apps/kepler
```

`kepler` with no command lists its commands.

## Play arena

Arena is a sample game, a project of blocks in `games/arena`: a hero, goblins, a fireball and lava. The player plays the project folder that it is given.

```bash
cargo run --release -p kepler-player -- games/arena
```

`--help` lists its options and keys.

## Play a project in a browser

The web page plays any project folder. It needs a browser with WebGPU, such as a current Chrome or Safari 26. This builds the page, cooks the project, and serves both on <http://localhost:8114>. It needs [Node](https://nodejs.org) 18 or newer.

```bash
cargo xtask tools && node apps/player/web/run.mjs serve games/playground
```

:::note
`node apps/player/web/run.mjs check <project> <script>` plays the keys of a script natively and in wasm, and compares the state after each tick. It needs no graphics card.
:::

To put a project on your own web server, put the page of `node apps/player/web/run.mjs build`, in `target/player-web`, and what `kepler build <project> --web` writes into one folder. The build holds only the files that the project names, never a hidden one.

## Play a script

A script plays a scene without a window: it gives inputs, lets time pass and says what it expects.

```json
{
  "seed": 7,
  "scene": {
    "effects": [{ "name": "GE_Burn", "duration": { "seconds": 3.0 }, "period": { "seconds": 0.5 },
                  "modifiers": [{ "attribute": "Health", "operation": "add", "value": -5.0 }] }],
    "controllers": [{ "name": "GC_Hero", "attributes": [{ "name": "Health", "base": 100.0 }] }],
    "entities": [{ "name": "hero", "controller": "GC_Hero" }]
  },
  "steps": [
    { "set": { "apply": { "effect": "GE_Burn", "to": "hero" } } },
    { "advance": 60 },
    { "observe": "hero.Health", "expect": 95 }
  ]
}
```

```bash
kepler play --script burn.json --out burn.replay
kepler replay check burn.replay burn.json
```

`play` records a replay. `replay check` plays it again and compares each state hash. The [determinism](concepts/determinism.md) page says why they are equal, and what `replay why`, `diff` and `branch` do with a replay.

## Next

- [The hub](concepts/hub.md) lets several agents work on one game.
- [Blocks](concepts/blocks.md) are reusable parts of a game.
- [UGAS](areas/ugas.md) is how a game describes its rules.
