---
title: Netcode
order: 7
section: areas
---

# Netcode

Kepler's netcode builds on what [determinism](../concepts/determinism.md) gives: the same bits on every platform, full snapshots, and an input journal. Client and server come first, with UGAS prediction, then peer-to-peer rollback.

:::warning
Multiplayer is being built. Today Kepler has the parts below. The server and the client come next.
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
