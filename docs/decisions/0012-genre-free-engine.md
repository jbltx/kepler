# 12. The engine holds no game: games are projects made of blocks

Date: 2026-12-31. Status: accepted.

## Context

Kepler exists so that agents can make any game, of any genre, on any platform. Arena is one sample, not the engine.

By the end of M3 part 1 that had slipped. Arena was compiled into the player and the CLI, and was the only game either could run. The player drew arena in Rust. The CLI spoke of heroes and goblins. Engine crates held arena's sound table and animation states, and net crates tested against arena. Then the coordinator planned a shooter as engine features: a first-person view in the player, and lag compensation for instant hits in the server. The owner stopped it.

## Decision

These rules hold for every change, and the gate checks what it can:

1. **The engine core holds no genre or game specifics.** `crates/` gives general primitives: an ECS, physics, rendering, input actions, networking, a camera whose controls are actions that a game binds. Not a first-person view, rounds, a hero, a fireball or a hit rule for shooters.
2. **Game features are blocks.** A block is a KB plus any resource good for the engine, code included: UGAS documents, playtests, systems written against `kepler-sdk` (run natively or as sandboxed wasm, see [decision 0013](0013-block-systems.md)), models, sounds, textures, shaders, screens, render stages and input documents. A block is made to be reused by other projects.
3. **A sample is a project made of blocks.** It sits in `games/<name>`: its project file, documents, assets and playtests. Its rules come from blocks. No sample leaks into the engine, the player or the CLI.
4. **The apps are generic.** `apps/player` and `apps/kepler` load any project. The CLI has no command, flag or shortcut for one game. A game feature is tested through blocks and sample projects.
5. **Clean before building.** A leak found in `crates/` or `apps/` is fixed before new features build on it.

## How to tell a primitive from a game feature

Ask: would a game of another genre use it as it is?
- A history of chosen components that a game can read back: a primitive. A ray against spheres, judged at the tick the shooter saw: a block.
- A camera with position, rotation and zoom as bindable controls: a primitive. "First-person view": a block, or the project's camera rig.
- A table of sounds per cue, loaded from the project: a primitive. A table that names `fireball-impact.wav`: a leak.

When unsure, it's a block. Moving a block into the engine later is easy; taking a genre out of the engine isn't.

## What the gate checks

The gate comes with [#909](https://github.com/jbltx/kepler/issues/909). Until it lands, only the review checks the rules. Then `cargo xtask rules` refuses:
- A dependency, normal or dev, from anything under `crates/` or `apps/` on `games/*` or `blocks/*`, and any read of their files from there.
- Words that name one game or genre in `crates/` and `apps/`, in code and docs, beyond `gates/rules/exceptions.txt`. Adding an exception loosens a gate, so it needs `gate-review`.

The leaks found on 2026-12-31 are listed in `gates/rules/genre-leaks.txt`. That list may only shrink: each cleanup step removes its lines, and it is empty when the cleanup ends.

The review brief makes a leak a P1.

## Consequences

- M3's remaining parts start with a cleanup: a test game for engine tests, project data for the engine's tables, SDK systems in blocks, a project format and a generic runtime, a generic player and CLI, then arena as blocks.
- Then come samples in five genres, each built from blocks: a fighting duel, a top-down shooter, an FPS, a 2D platformer and a puzzle game. See [plan-m3.md](../plan-m3.md).
- `games/duel`, a Rust crate, stays until its blocks replace it.
- Lag compensation (#897) was reverted.
