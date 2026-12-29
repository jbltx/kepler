---
title: Gameplay with UGAS
order: 1
section: areas
---

# Gameplay with UGAS

A game's rules are data: attributes, effects, tags and abilities, as [UGAS](https://github.com/jbltx/UGAS) specifies them. Kepler runs UGAS `1.0.0-draft.41` natively in `kepler-ugas`, and an agent changes the documents through [the hub](../concepts/hub.md) like any other file.

## Documents

A game keeps its UGAS documents in `entities/`, as YAML or JSON. `kepler-content` reads them, checks the names they use of each other, and lists everything that is wrong with one.

- **Attributes**, such as `Health`, live in attribute sets of a controller, with a base value and bounds.
- **Effects**, such as `GE_Burn`, change attributes: at once, for a duration, or every period.
- **Abilities**, such as `GA_Fireball`, have a cost, a cooldown and tasks: wait, apply an effect to a target, and more.
- **Gameplay cues** tell the presentation what to show and play. They never change state.

All UGAS state lives in the world, so snapshots, hashes and replays cover it. `kepler replay why` explains any value from it.

## Playtests

A playtest is a JSON script: `set` gives an input or presses keys, `advance` lets time pass, and `observe` with `expect` checks a value.

```json
{ "steps": [{ "set": { "cast": { "ability": "GA_Fireball", "by": "goblin", "at": "hero" } } },
            { "advance": 60 },
            { "observe": "hero.Health", "expect": 80 }] }
```

`kepler play --script <file> --game arena` plays one on arena. The hub runs the playtests of `playtests/` before it merges a workspace.

## Scripts

Scripts fill the gaps that UGAS names, such as damage formulas and custom tasks. A script is a Rust crate that depends only on `kepler-sdk`. It runs as wasm while people and agents edit it, and as native code in a shipped game. Both give the same bits.

`kepler-cook` builds a script and refuses it before anything runs if it could break [determinism](../concepts/determinism.md): it must be `#![no_std]`, have no `static`, no `unsafe` in native code, and no function that `crates/sim/clippy.toml` bans, such as `f64::sin`. A wasm script has at most 16 MiB of memory and is metered, so a runaway script stops at the same instruction on every machine.

:::note
Script state lives in the world, never in the script's own globals. So snapshots, rollback and hot reload work the same in wasm and native builds.
:::
