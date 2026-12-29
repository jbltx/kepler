---
title: Determinism
order: 1
section: concepts
---

# Determinism

The same build, content, seed and inputs give the same state hash at every tick, on Linux, macOS and in a browser. Replays, rollback, playtests that can be cached, and netcode all rest on that.

## Two worlds

The **simulation** holds the game state. Its state changes only when a tick runs, 60 times a second, and a tick depends only on the state before it and that tick's inputs.

The **presentation** draws, plays sound and reads devices. It reads snapshots and sends inputs, and never writes state. It can drop frames or not run at all, and the simulation gives the same result.

```
inputs ──► sim: tick ──► state ──► snapshot ──► render, audio, UI
              ▲            │
              └────────────┘        state hash per tick ──► replay
```

## What the simulation promises

| Topic | Rule |
|---|---|
| Numbers | UGAS values are `f64`, physics and transforms `f32`. Functions such as `sin` and `pow` come from `kepler-math`, which gives the same bits everywhere. No fused multiply-add. |
| NaN | Never enters state. Writing one is an error that names the system. |
| Time | A fixed tick of 60 Hz. Events due between two ticks run in the order they are due. |
| Random | `ugas-pcg32-v1`, with named streams saved in the state. |
| Order | Iteration order is part of the state. A snapshot restores it exactly. |
| Threads | One world runs on one thread. Other cores run other worlds. |

A game's own code follows the same rules. [Scripts](../areas/ugas.md#scripts) are checked for them when they are built.

## Snapshots and hashes

`kepler_ecs::World::save` writes the whole state, row order and the next entity ids included. `World::load` restores it, and the same ticks then give the same hashes. A restore works at any tick and in another process.

:::warning
State lives in the world. A value kept anywhere else, such as in a `static` or a cache, is missed by snapshots and breaks replays.
:::

## Replays

A replay holds the build, content and script hashes, the seed, the inputs, some snapshots and one hash per tick.

| Command | What it does |
|---|---|
| `kepler replay check <replay> <content>` | Plays it again. Each hash must be as recorded. |
| `kepler replay why <replay> <entity>.<attribute> @<tick> <content>` | Explains a value: which input, ability, effect and modifier made it. |
| `kepler replay diff <a> <b>` | Finds the first tick whose states differ, and what differs. |
| `kepler replay branch <replay> @<tick> <content>` | Goes on from a tick with other content or inputs, such as more damage. |

`kepler replay` with no command lists every option.
