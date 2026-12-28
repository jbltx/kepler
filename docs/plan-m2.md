# M2: Breadth

Accepted by the owner on 2026-12-27. "You" is the owner, "I" is the coordinator.

## Context

M1 is complete: two agents build arena together, and you can play it natively and in a browser. The [plan](plan.md) gives M2 about 14 topics. That is too much for one demo at the end.

So M2 has three parts. Each ends with a demo, and I stop there and show you. You chose the order and two designs:
- Agents first, then the game, then thinking characters.
- The hosted hub is a container that you host. I only build and test it here.
- A language model drives a character through the hub. The engine has no API key.

## Before part 1: the retrospective's changes

| Change | Issues | Your label? |
|---|---|---|
| The train refuses a PR without a review on record. A rule against `thread::sleep` in tests. A command that brings a branch up to date. | [#226](https://github.com/jbltx/kepler/issues/226), [#227](https://github.com/jbltx/kepler/issues/227), [#228](https://github.com/jbltx/kepler/issues/228) | yes, PR 1 |
| Holes in the rules: script tests read other checkouts, calls that ask the machine | [#57](https://github.com/jbltx/kepler/issues/57), [#103](https://github.com/jbltx/kepler/issues/103) | yes, PR 1 |
| Licenses and known security problems of dependencies. The gate builds the web page. Native and wasm comparison for queries, regions, UGAS and arena. | [#118](https://github.com/jbltx/kepler/issues/118), [#149](https://github.com/jbltx/kepler/issues/149), part of [#125](https://github.com/jbltx/kepler/issues/125) | yes, PR 2 |
| The browser build gets every document of a game without a list in Rust. Arena's Rust tests don't repeat its numbers. | [#229](https://github.com/jbltx/kepler/issues/229) | no |
| Run each script twice at other addresses | [#212](https://github.com/jbltx/kepler/issues/212) | no |

I collect everything for you into those two PRs, so you only add the label twice. Lanes don't wait for it.

## Part 1: agents work better together

The numbers in M1's demo log are the baseline. The first demo also showed what agents found hard.

| Lane | What | Paths | Done when |
|---|---|---|---|
| 1. Log | An edit and a submit can link a thread, decision or task. The log keeps scripts that came with a call, and says the workspace of a merge. It stores changes, not whole documents. ([#183](https://github.com/jbltx/kepler/issues/183), [#72](https://github.com/jbltx/kepler/issues/72)) | `crates/author/protocol` (own PR, first), `crates/author/hub` | 1,000 small edits of a 4 MiB document take under 50 MB, not 4 GB. Old logs still open. |
| 2. Audit and retro | `kepler audit <path, edit or time>` follows a value to its edit, reason, thread and playtests. `kepler retro` counts conflicts, refused calls, failed playtests and waiting. Both also as MCP tools. No LLM inside. | new `crates/author/audit`, `apps/kepler` | The three questions of issue [#112](https://github.com/jbltx/kepler/issues/112) are answered from the log of a real demo |
| 3. Less friction | Agents read `.md` files, look up the fields of a document type, see the scenes, and settle a conflict with "take theirs" or "keep mine". Playtest steps have names. | `crates/author/hub`, `apps/kepler` | The M1 demo's tasks again, with fewer refused calls |
| 4. Blocks | A folder with `block.toml`, `KB.md`, documents, scripts and playtests. `kepler block add`, `update` (three-way merge) and `list`. The registry is a folder or a git repository. Agents add a block through the hub, as a normal edit. First blocks: fireball and lava, taken out of arena. | new `crates/author/blocks`, `blocks/` | An empty game gets both blocks and passes their playtests. An update keeps local changes. |
| 5. Remote hub | TLS, one token per agent, limits per agent, a container. Localhost stays the default. | `crates/author/hub/src/server.rs`, `apps/kepler`, `deploy/` | An agent in another container joins with its token. A wrong or missing token, and plain HTTP, are refused. |

Lanes 1, 4 and 5 start together. 2 and 3 follow 1, because they use the same files.

**Security of lane 5.** It gets one extra review that only looks for ways in. I publish no image and open no port without asking you.

**Demo 1.** Two real agents build a small new game from the blocks, one of them from another container. They conflict and merge. `kepler audit` then explains a value back to the thread that decided it. A third agent reads `kepler retro` and proposes changes.

## Part 2: arena becomes a real game

| Lane | What | Done when |
|---|---|---|
| Characters | glTF models and skinned animation, cooked by content hash. Poses live in `crates/present` only. | The hero and goblins walk, cast and get hit, natively and on the web |
| Cues | Sound and effects from the `GameplayCue` events that `crates/sim/ugas/src/runtime.rs` already sends | Fireball and lava can be heard and seen. No sound changes a state hash. |
| Game UI | Data-driven screens: health, mana, cooldown, win and lose, a menu for keys. Not egui. | An agent changes the HUD through the hub |
| Goblins | Perception (UGAS §17.5), simple behavior as documents and scripts, attacks | A goblin sees you, chases you and hits you. Same hashes everywhere. |
| Rounds | Death with a ragdoll, respawn, winning and losing. Reuses the joints of `crates/sim/physics` and the ragdoll of `gates/scenes`. | A round can be won and lost in a playtest |
| Keys | Remapping (UGAS §11.8) | You change a key, and it is still changed after a restart |

- **Decisions first.** The sound library and the text and layout library each get a trial of at most half a day of agent time, and a page in `docs/decisions/`: [sound](decisions/0003-sound.md), [text and layout](decisions/0004-game-ui-text.md).
- **Models and sounds** must be CC0 or made by us. I ask you before I download any.
- **UGAS** stays at draft.37. draft.39 is out already. We move once, at the start of part 2, and only if §11.8 or §17.5 need it.

**Demo 2.** You play a full round with sound, natively and in a browser. Agents tuned it through the hub.

## Part 3: characters that think

| Lane | What | Done when |
|---|---|---|
| LLM characters | A session with the role `player` sees what its character sees, and sends actions. The input journal records each decision with its tick. A character without an answer in time uses its normal behavior. | A replay without any model gives the same hashes |
| 3D UI | Health bars, names and speech bubbles in the world | A goblin's words show above it |
| Post-processing | Bloom, tone mapping, anti-aliasing | Picture tests on this Mac, and the frame budget holds on the web |
| Gates | Benchmarks, miri and fuzzing. Two of them run at night. ([#124](https://github.com/jbltx/kepler/issues/124), [#125](https://github.com/jbltx/kepler/issues/125), [#126](https://github.com/jbltx/kepler/issues/126)) | A slowdown on purpose turns red |

**Demo 3.** You fight a goblin that a Claude session drives, and then watch the replay without one.

**M2 is done** when demo 3 passes, the gate, release hashes and nightly run are green on `main`, and the retrospective is merged.

## Not in M2

- Multiplayer and prediction (M3), packaging for other platforms (M4)
- UGAS scenarios that no demo needs ([#86](https://github.com/jbltx/kepler/issues/86), [#87](https://github.com/jbltx/kepler/issues/87), [#88](https://github.com/jbltx/kepler/issues/88), [#89](https://github.com/jbltx/kepler/issues/89))
- A block marketplace, and an editor for UI or animation

## How we work

As at the end of M1:
- About 4 agents at a time on this Mac, Opus 5.6 at medium effort. CI runs the full gate.
- One review and one fixer round per PR. P0 and P1 hold a PR back, the rest goes into a follow-up.
- Every review result is posted on its PR, also a clean one.
- Each lane is an issue with owned paths and "done when". Lanes touching the same files don't run at once.

## What I need from you

1. The `gate-change` label on two PRs, soon after the start.
2. Later, a server for the hub if you want one. Demo 1 works without it.
3. Play demos 2 and 3.

## Verification

For each part:

```bash
cargo xtask gate
cargo xtask hash-compare --release
cargo xtask timings
cargo test -p kepler --test demo
```

- The demo itself, with real agents, from a fresh checkout of `main`. Its log is kept as evidence.
- Part 1: `kepler audit` and `kepler retro` run on that log, and its numbers are compared with M1's.
- Parts 2 and 3: `node apps/player/web/run.mjs check` compares native and wasm, and you play it.

What I can't test here: a real server on the internet, and other GPUs than this Mac's.
