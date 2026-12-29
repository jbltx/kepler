# M3: Multiplayer

Draft for the owner. "You" is the owner, "I" is the coordinator.

## Context

M2 is complete: arena is a full round with sound, UI and goblins, and a Claude session can drive a character with a replay that needs no model. The [plan](plan.md) gives M3 one topic: client-server with UGAS prediction, then peer-to-peer rollback through a relay.

Kepler already has what netcode needs most: the same bits on every platform, full snapshots, and an input journal. M3 builds on that. It also has to prove the [vision](plan.md#context): agents make any genre, so the multiplayer layer stays general, and arena is only the first game on it.

M3 has three parts. Each ends with a demo, and I stop there and show you.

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

## Part 2: peer to peer with rollback

For games where every frame matters, such as fighting and racing games. No server runs the game: each peer runs it, predicts the others' inputs and rolls back when a real input arrives.

| Lane | What | Done when |
|---|---|---|
| Rollback | A session that keeps the last N snapshots, predicts missing inputs, and on a late input restores and runs again within the frame | Rolling back 8 frames fits the frame budget natively and on the web |

UGAS §13 assumes one server, so no section covers this. What we learn goes to UGAS as a proposal for a new section. Kepler's own snapshots and seeded random streams carry it.
| Relay | A small relay that forwards packets between peers that can't reach each other. Self-hosted as a container, like the hub. It never sees game state. | Two peers behind different NATs play through it |
| Desync | Peers exchange state hashes every few ticks. On a mismatch both save their journal, and `kepler replay` shows the first system that differs. | A desync on purpose is found within a second and named |
| Lobby | Join by code through the hub or the relay: create, join, ready, start. No accounts. | Two people join with a code |

**Demo 2.** A one-on-one duel in a small fighting sample, between this Mac and a browser, through the relay. Up to 8 frames of rollback, no visible jump, and the replay matches.

## Part 3: agents and other genres

M3 proves the multiplayer layer is general, and that agents can use it.

| Lane | What | Done when |
|---|---|---|
| Agents online | An agent joins a match as a player, through the same messages as a person. Its decisions stay in the journal. | Two Claude sessions play a match against each other, and the replay needs no model |
| Second genre | Agents build a small game of another genre from blocks, multiplayer from the start, as the first of the samples in [#421](https://github.com/jbltx/kepler/issues/421) | It passes its playtests online, built through the hub |
| Spatial audio | [#411](https://github.com/jbltx/kepler/issues/411): a sound source on an object is heard from where it is, from bare DSP blocks | Moving away from a goblin makes it quieter and moves it across the stereo field |
| Quality presets | [#423](https://github.com/jbltx/kepler/issues/423): presets defined by the game, per platform, switched at run time from a settings menu | Arena's settings menu switches presets without a restart |

Spatial audio and presets touch no netcode, so they run alongside the other parts on the VM.

**Demo 3.** Two agents play the new genre online, then you join the match. You change the graphics preset in the game's menu while it runs.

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

1. Choose the order: client-server first (as the plan says), or rollback first.
2. Play demos 1, 2 and 3. Demo 2 needs a second device or a friend with a browser.
3. Later, a machine for the relay if you want to try it over the internet. The demos work on this Mac.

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
