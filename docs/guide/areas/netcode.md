---
title: Netcode
order: 7
section: areas
---

# Netcode

Kepler's netcode builds on what [determinism](../concepts/determinism.md) gives: the same bits on every platform, full snapshots, and an input journal. A project runs on a server that players join, or peer to peer with rollback.

:::warning
Multiplayer is being built. Peers join by an address and a room for now. Joining by code, and from a page, come next.
:::

## Snapshot deltas

`kepler-delta` sends a client the newest snapshot as a delta against the last one it acknowledged. The client rebuilds the exact bytes of `World::save`, and `World::load` refuses them unless they hash to the server's hash.

```text
server                                   client
encoder.push(world.save()?)?
let packet = encoder.encode(acked);  ──►  let rebuilt = decoder.decode(&packet)?;
                                          world.load(rebuilt.snapshot())?;
acked = Some(tick)                   ◄──  let tick = decoder.keep(rebuilt); // send tick back
```

A part of the snapshot that didn't change costs one bit. It uses no clock, thread or randomness, so it gives the same bytes natively and in a browser.

## A bad network on purpose

`kepler-netsim` is a network between two endpoints that delays, jitters, loses, reorders and duplicates what they send, all from a seed. The same seed and sends give the same arrivals, so a run that failed runs again the same way. It has no clock: the caller moves time forward, in ticks or any other unit.

## Prediction

`kepler_ugas::prediction` lets the client that owns an entity predict its own abilities, as UGAS §13.4–13.8 specify. The server answers with what it resolved and its own state of the entity. A confirm keeps what the client predicted, and a reject takes away the cost, the cooldown and the tags of that activation. What the runtime doesn't predict yet goes to the server.

## Peer to peer, with rollback

The player runs any project with up to 16 players and no server of the game. They meet in a room of a relay, which forwards what they send and reads none of it:

```bash
kepler relay serve                       # prints its address and certificate hash
kepler-player <project> --relay https://127.0.0.1:4434 --cert-hash <hash> --room 7 --players 2 --player 0
kepler-player <project> --relay https://127.0.0.1:4434 --cert-hash <hash> --room 7 --players 2 --player 1
```

**The start.** Each peer first says which project, documents, code and version of Kepler it runs, how many players it counts, and its state hash before the first tick. If anything differs, both stop and say what. The players get their roles by their numbers, as if they had joined a server in that order, so every peer gives the same seats.

**The run.** `kepler_rollback::Session` runs each tick at once and guesses the inputs that haven't come. When a guess was wrong, it goes back and runs those ticks again. The picture then moves to the corrected place a step a frame, and each [cue](audio.md#cues) still plays once. Inputs apply 2 ticks after the key, and the run goes at most 8 ticks past the last inputs of each peer. So it is smooth up to about 150 ms from peer to peer, and waits now and then past that. The peer that runs ahead slows down a little, so that one doesn't wait for the other at each late packet.

**Waiting.** The player says whom it waits for. While one peer is gone, the others stand still: nobody takes its place, and it can't come back to the same run. A window that is covered plays on.

**A desync.** Peers compare state hashes every 10 ticks. If two differ, the run stops and says the tick and both hashes. Write a replay on each side with `--replay` and compare them with `kepler replay`.

**The replay** has the ticks whose inputs all came, without guesses, so the ones of all peers are the same run. `kepler replay check` plays them again.

With `--hashes <n>` the player draws nothing and prints the state hash of each of the first ticks, in real time. `--script` presses keys. Two such players on one machine test a project peer to peer.
