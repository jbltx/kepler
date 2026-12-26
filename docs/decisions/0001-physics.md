# 1. Jolt for physics

Date: 2026-12-26. Status: accepted.

## Decision

Physics runs on Jolt 5.7, through the raw crate `oxijolt-sys`, pinned at 2.0.1 and built from source with `cross-platform-deterministic`. Rapier was the alternative.

## Trial

Both engines ran the same three scenes behind one interface: a box stack, ragdolls with joint limits, and characters on terrain. Each scene adds and removes bodies while it runs. Rapier 0.36.1 had its pending determinism fixes applied ([rapier#1074](https://github.com/dimforge/rapier/pull/1074), [parry#468](https://github.com/dimforge/parry/pull/468), [glamx#10](https://github.com/dimforge/glamx/pull/10)). The code is on the branch [`trial/physics`](https://github.com/jbltx/kepler/tree/trial/physics), the Linux run is [here](https://github.com/jbltx/kepler/actions/runs/51968051945).

**Both passed every required check:**

- Equal hashes for 10,000 ticks on macOS arm64, Linux x64 and wasm32.
- Restore at 60 ticks per scene, into the live world with other bodies and into a new world, then 400 equal ticks. From 10 of them also in a new process.
- Snapshots made on the Mac continue with equal hashes on Linux x64 and in wasm.

So the plan's rule decides: if Jolt passes, we use Jolt.

**One thread, 10,000 ticks per scene:**

| Scene | | Jolt, M1 Max | Rapier, M1 Max | Jolt, Linux x64 | Rapier, Linux x64 |
|---|---|---|---|---|---|
| Stack | step, median / p99 | 0.029 / 0.060 ms | 0.021 / 0.041 ms | 0.038 / 0.079 ms | 0.025 / 0.048 ms |
| Ragdolls | step, median / p99 | 0.066 / 0.174 ms | 0.109 / 0.315 ms | 0.077 / 0.179 ms | 0.104 / 0.302 ms |
| Characters | step, median / p99 | 0.050 / 0.085 ms | 0.487 / 1.316 ms | 0.061 / 0.110 ms | 0.483 / 1.116 ms |

| Scene | Snapshot, Jolt | Snapshot, Rapier | Save and load, Jolt | Save and load, Rapier |
|---|---|---|---|---|
| Stack | 18 KB | 105 KB | 0.09 ms | 0.22 ms |
| Ragdolls | 41 KB | 322 KB | 0.20 ms | 0.77 ms |
| Characters | 8 KB | 158 KB | 0.05 ms | 0.36 ms |

Save and load times are from the M1 Max.

| Clean release build of the trial | Jolt | Rapier |
|---|---|---|
| M1 Max, 10 cores | 18 s | 33 s |

In the ragdoll scene, the worst swing past its limit in a tick was 0.016 rad in the median tick with Jolt and 0.84 rad with Rapier, both with default solver settings and the same limits. The worst gap between joint anchors was 3.9 mm against 2.1 mm in the median tick, and 12 cm against 20 cm at the worst moment.

## What we learned

- The safe crate `oxijolt` can't do what we need. It refuses to restore a state after a body was created or removed, or in another process. The raw layer can, if we own the ids and make the set of objects match first. That is why `kepler-physics` uses `oxijolt-sys`.
- The determinism option matters. Without it, Jolt's hashes differ between the Mac and wasm from the first ticks.
- Rapier without its pending fixes also gave equal hashes in these scenes. The reported bugs are real, but our scenes don't reach them.
- Jolt doesn't wake a sleeping body when its support or its joint is removed. `kepler-physics` does that itself.

## Not tested

- Windows, Linux arm64, and browsers other than through Node's engine.
- More than about 100 bodies in a scene, vehicles, soft bodies, motors, and characters that collide with each other.
- Debug builds of Jolt, and compilers other than those of the CI image, Xcode and wasi-sdk 34.

## Risks

`oxijolt-sys` is three months old and mostly one person's work. It is pinned and builds from the sources in the crate, so a fork needs no change on our side beyond one line.
