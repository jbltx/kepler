# 5. Snapshot deltas: XOR per part, then deflate

Date: 2026-12-29. Status: accepted by the coordinator.

## Question

How does the server send a client only what changed since the last snapshot that client acknowledged? The client must end up with the server's exact snapshot bytes, so its state hashes the same: full snapshots stay the source of truth for hashes. It must work natively and in a browser, at 60 ticks a second, for 8 clients.

## Decision

The server diffs the snapshot bytes of `World::save`, part by part, against the snapshot the client acknowledged last, and compresses the result with deflate at level 1.

- The snapshot is cut where `save` already cuts it: the entity table, then each part by name. A part whose bytes didn't change costs one bit. A changed part is sent as its new length and its bytes XOR the old ones, so the bytes that stayed the same become zeros.
- The packet is the tick, the state hash, the tick of the baseline, then the compressed delta. The client puts the parts together, writes the server's hash into the header, and loads it. `World::load` refuses the bytes unless they hash to the server's hash, so a wrong delta can't pass unseen.
- With no acknowledged snapshot in the last 64 ticks, the server sends the full snapshot, compressed the same way.
- Compression is `miniz_oxide`, which is pure Rust, builds for wasm32, and is already in `Cargo.lock` through `png`.

Neither `kepler-ecs` nor any part changes for this. The delta reads only the bytes that `save` writes, so it works for every game and every part, also for Jolt's state, which is one opaque blob.

## Trial

A scratch crate ran arena's two rounds, `rounds-won.json` and `rounds-lost.json`: 6402 ticks, the hero, two goblins, fireballs, lava and ragdolls. The server saved a snapshot after each tick and sent one packet per tick to one client. Acknowledgements came back after one tick (LAN) or after 9 ticks, which is 150 ms, with 2% of packets and 2% of acknowledgements lost, from a seeded generator. The client rebuilt each snapshot, loaded it into its own arena and compared `World::hash` with the server's. To check the check, one damaged byte at tick 100 had to make `load` fail, and did.

Snapshots are 2025 to 12529 bytes, 4427 on average. Jolt's state is most of it: 1.6 to 4.2 KB on average and up to 10.9 KB with ragdolls. It changes on 17% of the ticks, and stays the same while nothing moves. The tick and UGAS's clock change on every tick, everything else rarely.

Bytes per client per tick, at 60 ticks a second. Each packet counts 20 bytes for the tick, the hash and the baseline, and no UDP header. "Changed parts" is what per-part change tracking in `kepler-ecs` would send: the trial compared each part's bytes, which is as precise as tracking can get.

| Scheme | Compression | LAN, mean | 150 ms, 2% loss: mean | p50 | p99 | max | Over 1200 B |
|---|---|---|---|---|---|---|---|
| Full snapshot | none | 4423 | 4423 | 2285 | 12321 | 12525 | 100% |
| Full snapshot | deflate 1 | 1967 | 1967 | 930 | 6251 | 6388 | 49% |
| XOR, whole snapshot | lz4 | 363 | 561 | 67 | 4885 | 7405 | 12% |
| XOR, whole snapshot | deflate 1 | 331 | 514 | 77 | 4417 | 6571 | 12% |
| Changed parts | lz4 | 627 | 682 | 50 | 6199 | 6459 | 13% |
| Changed parts | deflate 1 | 550 | 599 | 39 | 5531 | 5733 | 13% |
| **XOR per changed part** | lz4 | 317 | 461 | 48 | 4099 | 6303 | 11% |
| **XOR per changed part** | **deflate 1** | **271** | **409** | 36 | 3699 | 5560 | 11% |
| XOR per changed part | deflate 6 | 256 | 389 | 35 | 3572 | 5217 | 11% |

At 150 ms and 2% loss the chosen scheme sends 24.5 KB a second to each client, and 196 KB a second for 8. Full snapshots would be 265 KB a second to each. Every packet that arrived, in every scheme, gave the server's hash: 0 mismatches.

CPU per tick, in µs, in release, on an AMD EPYC 7702 VM with a load of 19 to 35 on 32 cores, so the times are rough:

| | Full, none | Full, deflate 1 | XOR whole, lz4 | Changed, lz4 | XOR per part, lz4 | XOR per part, deflate 1 |
|---|---|---|---|---|---|---|
| Server: encode, per client | 13 | 74 | 28 | 30 | 24 | 45 |
| Client: rebuild the snapshot | 14 | 46 | 18 | 24 | 21 | 33 |

The server saves once per tick, whatever it sends: 48 to 80 µs. A hash is 50 to 68 µs. For 8 clients the encodes take about 0.36 ms of the 16.7 ms tick, less when clients share a baseline, since they then get the same packet. On the client, `load` and `hash` take 290 to 350 µs, the same for every scheme: that is Jolt restoring its state.

**Quantised transforms** were measured on the same ticks, from the hero, the goblins and each ragdoll part, 8.4 transforms per tick on average. At 1 mm and a 32-bit rotation, all of them take 84 bytes a tick, and only those that changed 11 bytes. But only 38043 of 160608 coordinates came back with the same bits. And Jolt's state holds more than transforms: velocities, contacts, sleep timers. A client can't rebuild the server's state from them, so its hashes can't match.

## Not tested

- **The browser.** The scheme is pure Rust and miniz_oxide builds for wasm32, but no page decoded a packet.
- **More than one client.** The 8-client numbers are the one-client numbers times 8.
- **Fewer packets than ticks**, such as 20 a second. A baseline is then older, and a delta larger.
- **Packets over the MTU.** 11% of the chosen packets are over 1200 bytes, up to 5.6 KB, so the wire lane needs fragments, or a full snapshot on the reliable channel.
- Other games. Arena has 3 characters. A game with many moving bodies changes Jolt's state on every tick.

## Options left out

| | Why not |
|---|---|
| XOR of the whole snapshot | When a part grows, such as when a ragdoll appears, every byte after it moves, and the XOR stops being zeros. 25% more bytes at 150 ms. |
| Change tracking per part or per row in `kepler-ecs` | Without XOR it sends 47% more than the chosen scheme: a changed part goes whole, and Jolt's blob is most of the state. Tracking per row can't look into that blob at all. It also needs a flag in every part, that each write sets and nothing forgets, or a delta goes wrong silently. Comparing the bytes that `save` writes anyway gives the same answer with no change to the ECS. |
| Quantised transforms | Small, but lossy: the client's state can't hash as the server's, and Jolt can't be restored from transforms. |
| lz4 (`lz4_flex`) | About half the encode time of deflate 1, but 13% more bytes, and a new dependency. Both costs are small. Bandwidth matters more for players on a phone. |
| deflate 6 | 5% fewer bytes than level 1 for 40% more time to encode. |
| A real binary diff, such as bsdiff or VCDIFF | Finds moved bytes, but the parts already line up by name, and these cost much more CPU. |

## What would change it

- **A game where Jolt's state changes on every tick**, with many bodies. Then the blob is most of every packet. The next step is to save only the bodies that are awake, through Jolt's state filter, as a part of its own.
- **Showing other players smoothly** (lane 3) only needs where they are. Quantised transforms could then go on their own channel, for display only, next to the exact deltas that prediction restores.
- **The server's CPU** with many clients on different baselines. Then lz4, or encoding once per baseline tick and sharing the packet.
- **Bandwidth** on a slow link. Then deflate at a higher level, or fewer packets a second.
