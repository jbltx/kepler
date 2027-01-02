# M3: Multiplayer

Accepted by the owner on 2026-12-29, client and server first. "You" is the owner, "I" is the coordinator.

## Context

M2 is complete: arena is a full round with sound, UI and goblins, and a Claude session can drive a character with a replay that needs no model. The [plan](plan.md) gives M3 one topic: client-server with UGAS prediction, then peer-to-peer rollback through a relay.

Kepler already has what netcode needs most: the same bits on every platform, full snapshots, and an input journal. M3 builds on that. It also has to prove the [vision](plan.md#context): agents make any genre, so the multiplayer layer stays general, and arena is only the first game on it.

M3 has three parts. Part 1 ended with demo 1. Parts 2 and 3 were planned again on 2026-12-31: see the reset below.

## Before part 1: the retrospective's changes

The [M2 retrospective](retrospectives/m2.md) asks for five changes. They come first, since M3 will run more workers at once.

| Change | Done when |
|---|---|
| `cargo xtask coverage --like-ci`, run by `update` and the quick checks | A worker sees a coverage drop before it pushes |
| `gate-review` as its own check that a status starts | Setting it turns the check green without a rerun |
| Merge only on a green `main`: a required `main-green` check, runs on `main` never cancelled | A PR can't merge while `main` is red |
| A review record in one format, checked by `cargo xtask rules` | A script counts every review of M3 |
| A red scheduled run opens an issue `nightly red: <job>` | Each red nightly has an issue within an hour |

Also from M2: render and editor tests crash in parallel on software Vulkan ([#451](https://github.com/jbltx/kepler/issues/451)), so a worker on the VM can't run the full gate. That gets fixed first too.

## Decisions first

Each gets a trial of at most half a day of agent time and a page in `docs/decisions/`.

- **Transport.** UDP natively. In the browser: WebRTC data channels, WebTransport, or WebSocket as a fallback. The trial measures latency, loss handling and how much Rust each needs on both sides.
- **Snapshot deltas.** How a server sends state that changed, against the last state a client acknowledged. Full snapshots stay the source of truth for hashes.

## Part 1: client and server

One authoritative server, several clients. Each client predicts its own character and corrects itself from the server's snapshots.

| Lane | What | Paths | Done when |
|---|---|---|---|
| 1. Wire | Messages between client and server: inputs with their tick, acknowledgements, snapshot deltas, a clock sync. Reliable and unreliable channels over the chosen transport. A change to `kepler-protocol` is its own PR and merges first. | new `crates/net/wire`, `crates/author/protocol` | A native client and a browser client talk to one server on this Mac |
| 2. Server | Runs the sim at a fixed tick, takes inputs late or early within a window, sends each client what it needs to see | new `crates/net/server`, `apps/kepler` | 8 clients on one server, the tick budget holds |
| 3. Prediction | A client runs ahead with its own inputs, restores the server's snapshot and runs its inputs again when they disagree. Abilities follow UGAS §13.4–13.8 and §8.8: prediction keys, a bounded window, confirm or reject, cues unwound on a reject. Our runtime has none of it yet, and about 74 conformance scenarios cover it. Others are shown slightly in the past, smoothed. | new `crates/net/client`, `crates/sim/ugas` | With 150 ms and 2% loss, your own character never jumps, the UGAS prediction scenarios pass, and every client ends with the server's hashes |
| 4. Bad network | A network simulator with delay, jitter, loss, reordering and duplicates, seeded, so a failing run can be run again. A gate runs the arena round through it. | new `crates/net/sim`, `gates/` | A bug in prediction on purpose turns the gate red |

Lane 1 starts first. 2 and 4 follow it, 3 needs 2.

**Security.** The server trusts nothing from a client: inputs only, checked against the action set. It gets one extra review that only looks for ways in. I open no port and publish no image without asking you.

**Demo 1.** You and a goblin-driving Claude session play arena together, you on this Mac, a second player in a browser, with 150 ms of simulated lag. Then the replay of the server gives the same hashes as each client.

## Reset, 2026-12-31: the engine holds no game

Part 1 left arena compiled into the player and the CLI, and the coordinator then planned a shooter as engine features. The owner stopped it. [Decision 0012](decisions/0012-genre-free-engine.md) sets the rules: no genre or game specifics in `crates/` or `apps/`, game features are blocks (a KB plus any resource, code included), samples are projects made of blocks, and the player and the CLI are generic. Lag compensation (#897) was reverted.

Already merged and general, so it stays: rollback (#874), the relay (#876), desync detection (#888), the lobby (#899), the audio DSP primitives (#879), quality presets as data (#880), an agent joining a match (#884, made generic in step 6). `games/duel` (#904) stays only until its blocks replace it.

## Part 2: cleanup, before any new feature

One issue per step, in this order:

| Step | What | Done when |
|---|---|---|
| 0. Gate | `cargo xtask rules` refuses a dependency from `crates/` or `apps/` on `games/*` or `blocks/*`, and words that name one game or genre there | Today's leaks are listed in `gates/rules/genre-leaks.txt`, which may only shrink. A new leak fails. The list is empty after step 7 |
| 1. Test game | `crates/sim/testgame`: a tiny game for the engine's tests. The net tests stop using arena. Arena's own tests are those of its project, in `games/arena/tests` | No crate under `crates/` depends on a game |
| 2. Engine tables as data | The sound table and the animation states load from the project, like render presets | No game's files or names in `present/audio` or `present/anim` |
| 3. Blocks carry code | `kepler-sdk` systems: Rust that runs each tick over the components it declares, natively or as sandboxed wasm. A block can carry any resource: systems, documents, models, sounds, shaders, screens, render stages. Decision 0002 changes with it | A block with a system runs the same natively, in wasm and on the web |
| 4. Projects and a generic runtime | A project file names a game's documents, blocks in tick order, screens, assets, input and roles. `crates/sim/runtime` runs any project as a `Game` | A project with no Rust of its own runs and replays |
| 5. Generic player | The player loads a project and draws it from its presentation documents. The camera's controls are actions the project binds | No game in `apps/player` |
| 6. Generic CLI | `serve-game`, `play`, `play --join` and `hub player` take any project. Roles and actions come from the project | No game in `apps/kepler` |
| 7. Arena as blocks | Arena's rules become reusable blocks (rounds, chase, perception, minds, regions). `games/arena` keeps its project, documents, assets and playtests | Arena plays from its folder in the native and web players, online and in the hub |

## Part 3: samples of five genres, each made of blocks

Each sample is a project in `games/`. Its genre logic sits in blocks under `blocks/`, made for reuse. Before each sample, I list the engine primitives it needs and check each one is general. Anything only one genre uses is a block. You see each sample's issue list before the first one starts.

1. **Fighting duel**: blocks for moves, attack frames and hit boxes, and rounds (from arena). Peer to peer with rollback through the relay and lobby. It replaces `games/duel`.
2. **Top-down shooter**: blocks for weapons, projectiles and pickups. Client and server.
3. **FPS**: reuses the shooter's blocks. The look and the hit rules are blocks over the camera's controls. If hit checks need past positions, the engine gets only a general history of chosen components.
4. **2D platformer**: blocks for movement, collectibles and hazards, over general 2D primitives.
5. **Puzzle** (match-3 or Sokoban): blocks for grid rules and scoring, with touch input.

Spatial audio ([#411](https://github.com/jbltx/kepler/issues/411)) continues once the sound table is data (step 2).

**Demo 2.** The duel between this Mac and a browser, through the relay. Up to 8 frames of rollback, no visible jump, and the replay matches.

**Demo 3.** Two agents play the top-down shooter online, then you join. You change the graphics preset in the game's menu while it runs.

**M3 is done** when demo 3 passes, the gate, release hashes and nightly run are green on `main`, and the retrospective is merged.

## Not in M3

- A hosted relay or game servers in Kepler Cloud, and accounts. `kepler auth login` ([#452](https://github.com/jbltx/kepler/issues/452)) comes with the Cloud, in its own repo.
- XR ([#397](https://github.com/jbltx/kepler/issues/397)) and packaging for other platforms: M4
- Matchmaking by skill, voice chat, anti-cheat beyond a server that trusts no input
- More than 16 players in one match

## How we work

- Workers on the Bokken VM, about 8 at a time, plus this Mac. CI runs the full gate.
- One review per PR. P0 and P1 hold a PR back, the rest goes into a follow-up.
- Each lane is an issue with owned paths and "done when". Lanes touching the same files don't run at once.
- Assets for the samples come from `unity ai` on Struckd, with your budget for each session.

## What I need from you

1. Play demos 1, 2 and 3. Demo 2 needs a second device or a friend with a browser.
2. Later, a machine for the relay if you want to try it over the internet. The demos work on this Mac.

## Verification

```bash
cargo xtask gate
cargo xtask hash-compare --release
cargo test -p kepler --test demo
```

- Each demo from a fresh checkout of `main`, with its log kept as evidence.
- The bad-network gate runs on every PR. Long seeded runs with more loss run at night.
- Hashes of every client and peer match the server's or each other's at the end of each demo.

What I can't test here: real networks between continents, and NATs that the relay can't cross.
