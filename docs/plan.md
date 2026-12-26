# Kepler rewrite

> The plan as accepted on 2026-12-26. It is the source of truth for scope and milestones. Where M0 found something out, the note is marked **Since then**.

## Context

The current repo is a C++20 engine with an Electron editor. Much of it is stubs: the DX12 backend, the 19 MCP tools, the "Jolt-style" physics. Nine open PRs (18 to 26) pull it toward CEF. None of it was built for determinism, and that can't be added later.

We replace all of it. The new Kepler is a deterministic simulation that agents can author, play, replay and question. Rendering, audio and the editor only observe it.

Your decisions:

| Topic | Choice |
|---|---|
| Hosting | Private, personal account. We write our own merge queue. |
| First milestone | Playable vertical slice |
| Autonomy | Merge when gates pass. I stop at milestone ends and for gate changes. |
| Workers and fixers | Cloud sessions. A fresh fixer for each review round. |
| Scripting | Rust, wasm while authoring and native when shipped |

## Technology choices

| Area | Choice | Why |
|---|---|---|
| Native language | Rust | One codebase for native and wasm. The compiler and lints can enforce determinism rules, and that matters when agents write most of the code. |
| Scripting | Rust. Wasm while authoring, compiled into the player when shipped on native. The web player runs the wasm. | You picked it after the bake-off below. Shipped native games need no JIT, so iOS and consoles work at full speed. |
| Graphics | wgpu, shaders in WGSL | Covers Vulkan, Metal, DX12 and WebGPU. A thin `kepler-gpu` layer leaves room for console backends. |
| Physics | Jolt 5.7 through `oxijolt`, confirmed by a trial in M0. Rapier is the fallback. | See "Physics" below. |
| ECS | Our own, small | Snapshots must restore exact row order, or iteration differs after a rollback. General-purpose ECS crates don't promise that. |
| Editor UI | egui on the shared renderer | Native and web from one codebase, no CEF. Game UI is a separate data-driven system, in M2. |
| Gameplay | UGAS `1.0.0-draft.37`, vendored and checksummed | Native Rust runtime, graded by the UGAS conformance corpora. |
| License | MIT OR Apache-2.0 | Rust convention, compatible with UGAS (MIT). |

## Scripting numbers

UGAS data covers most gameplay. Scripts fill the gaps the spec names, such as damage formulas and custom tasks.

**Results** (2026-12-26, M1 Max, 1,000 entities, wasmtime 52, Luau 0.748, AssemblyScript 0.28.21). Every build gave the same state hash after 1,000 ticks.

| Candidate | Script time per tick | Against native | Edit to running |
|---|---|---|---|
| Rust native | 0.12 ms | 1x | not measured |
| Rust wasm | 0.21 ms | 1.8x | about 0.18 s |
| AssemblyScript wasm | 0.29 ms | 2.5x | about 0.63 s |
| Luau codegen | 0.55 ms | 4.8x | about 1 ms |
| Luau interpreter | 2.75 ms | 24x | about 1 ms |
| Rust wasm, no JIT | 5.1 ms | 44x | not measured |
| AssemblyScript wasm, no JIT | 8.6 ms | 74x | not measured |

- Wasm memory snapshot and restore: 0.02 ms for 0.5 MB. Luau has no built-in way to snapshot a VM.
- Agents: 5 of 5 first try in all three languages. The tasks were too easy to separate them.
- In Rust wasm, instruction metering costs about 3%. NaN canonicalization on every operation costs over 2x, so we check for NaN where scripts write state instead.
- Luau's `math.sin`, `pow` and `exp` call the system math library. We would have to replace them.
- Not tested: browsers, x64, wasm compiled ahead of time to native code, and a script crate with real dependencies.

Script state lives in engine memory, never in script globals. Snapshots, rollback and hot reload then work the same in wasm and native builds.

## Physics

| | Jolt 5.7 (`oxijolt` 2.0.1) | Rapier 0.36.1 |
|---|---|---|
| Cross-platform determinism | An official build option, [about 8% slower](https://github.com/jrouwe/JoltPhysics/blob/v5.7.0/Docs/Architecture.md#deterministic-simulation). Every Jolt build checks it on 14 platforms, wasm included. | Its `enhanced-determinism` option has open bugs. [Joint limits differ between Windows and Linux](https://github.com/dimforge/rapier/issues/1112), and ragdolls need joint limits. The [fix](https://github.com/dimforge/rapier/pull/1074) isn't merged. |
| Rollback | Save and restore are built in | Full snapshots. Open bugs when [a pipeline is reused after a rollback](https://github.com/dimforge/rapier/issues/1053), with a workaround. |
| Speed | [8.67 ms median, 10.0 ms p99](https://github.com/raybello/fate/pull/10) on a third-party vehicle scene | 7.94 ms median, 10.6 ms p99 on the same scene |
| Joint stability, same scene, default settings | 3.7 cm maximum drift | 25.5 cm maximum drift |
| Game features | Ragdolls mapped to animation, two character controllers, wheeled and tracked vehicles, soft bodies | Joints, character controller, vehicle controller, soft bodies |
| Rust and wasm | C++ behind bindings. `oxijolt` builds for our wasm target, single-threaded, and [its CI compares wasm with native](https://github.com/pockerhead/oxijolt/blob/main/docs/determinism.md). | Pure Rust |
| Main risk | `oxijolt` is three months old and mostly one person's work | The determinism fixes have waited since November |

**Since then:** the trial confirmed Jolt. See [decision 1](decisions/0001-physics.md).

Speed doesn't decide it. Determinism and ragdolls do, and Jolt is ahead on both. We pin `oxijolt`, build Jolt from source instead of using its prebuilt binaries, and keep a fork ready.

**Trial (first step of M0).** Both engines sit behind one small `kepler-physics` interface and run three scenes: a box stack, ragdolls with joint limits, and characters on terrain. Rapier gets its pending fixes applied.

Must pass:
- Equal hashes for 10,000 ticks on macOS arm64, Linux x64 and wasm32.
- Restore at any tick, then continue with equal hashes. This includes bodies created or removed since the snapshot, and loading it in a new process.

Then I compare single-thread step time, snapshot size and build time. If Jolt passes, we use Jolt. If only Rapier passes, we use Rapier. If both fail, I stop and bring you options. The losing backend is deleted.

## Determinism contract

Same build, content, seed and inputs give the same state hash at every tick, on every platform.

- **Two worlds.** `sim` crates hold game state. `present` crates (render, audio, UI, editor) read snapshots and send inputs. They never write state.
- **Numbers.** UGAS values are `f64`, because the spec uses binary64. Physics and transforms are `f32`. Only `kepler-math` may provide sin, pow, min, max and similar, using the pure Rust `libm`. No fused multiply-add. A NaN reaching state is an error that names the system.
- **Time.** Fixed 60 Hz tick. UGAS events due between two ticks run in due-time order inside the tick.
- **Random.** `ugas-pcg32-v1` everywhere, with named streams saved in state.
- **Scripts.** CI runs each script as wasm and as native code and compares hashes. The wasm build is metered, so a runaway script stops at the same instruction on every host. NaN is rejected where scripts write state. Untrusted blocks stay in wasm until someone reviews them, because native code has no sandbox.
- **Threads.** One world runs on one thread. We use the other cores to run many worlds at once, which helps agents more.
- **Enforcement.** Clippy bans `HashMap`, system clocks, OS random, threads and std float functions in `sim` crates. CI compares state hashes between x64, arm64 and wasm32.

First risk to test: physics. The trial above is the first step of M0.

## Replay and analysis

A replay file holds the build, content and script hashes, the seed, the input journal, periodic snapshots and one hash per tick. Agents and people use the same commands:

- `kepler play --script`: same steps as UGAS playtests (`set`, `advance`, `observe`).
- `kepler replay why <entity.attribute> @tick`: the chain of input, ability, effect and modifier behind a value.
- `kepler replay diff a b`: first tick that differs, and which subsystem.
- `kepler replay branch @tick`: change data or input, then run on. This answers "what if damage were 20?".
- `kepler sweep`: hundreds of headless runs over seeds and parameters, with a summary table.

## How agents work together across sessions

This is `kepler-hub`: one process per project, and the only writer of shared project state.

**Two facts shape it.** An agent only sees new information when it makes a tool call or its harness wakes it. MCP dropped protocol sessions in its [2026-07-28 revision](https://modelcontextprotocol.io/specification/2026-07-28/changelog). So the hub can't rely on pushing messages, or on a live connection to know who is there.

```
Claude / Codex ─ MCP ────────┐
Editors (native, web) ─ WS ──┼─ kepler-hub ─ ordered log ─ project files (git)
Players, playtests ─ WS ─────┤      │
CI, scripts ─ CLI ───────────┘      └─ sessions, tasks, claims, threads, replays
```

1. **Identity.** `session.open` returns a handle that the agent passes on each call. It is tied to a durable agent identity with a role, goal and permissions. A lease expires if the agent goes silent, and its claims are released.
2. **One ordered log.** Every edit, message, claim, decision and playtest result gets a sequence number. Each agent has a cursor into the log.
3. **Edits are transactions.** An edit is semantic, such as "set `GE_Burn.period` to 0.5". It lists the paths the agent read and the revision it saw. If none of them changed, the hub rebases and applies it. If one did, the hub returns the new value, who changed it and why. No CRDT: merged text can still be a broken game.
4. **Workspaces.** Each session edits a cheap copy-on-write fork, playtests there headless, then submits. The hub validates schemas and references, runs the affected playtests and merges.
5. **Claims.** A claim says "I'm working on `abilities/fire/**`". It is advisory for data and exclusive for binary files that can't merge.
6. **Delivery, in three ways.**
   - Each tool result carries a short inbox: only items that touch the agent's claims, reads or threads.
   - `kepler hub wait` blocks until something relevant happens, then exits. The harness runs it in the background and wakes the agent, like your `wait-for-review.sh`.
   - Editors and players get live updates over WebSocket.
7. **Messages point at things.** A message goes to a session, a role or a path, and links to `doc@rev`, `replay#tick` or an entity. The receiver opens the same evidence instead of trusting a summary.
8. **Resuming.** `session.brief` gives a new or compacted session its goal, open tasks, decisions and what changed since its cursor. Decisions and tasks are also written to git, so they outlive the hub.
9. **Breaks nobody caused alone.** When two valid edits fail together, the hub finds the pair by bisecting. It then opens a thread to both sessions with the failing replay attached.
10. **Trust.** Text from another agent is marked as data, never as an instruction. Permissions are checked per session. The hub listens on localhost by default, and remote access needs TLS and a token.

The hub also registers running games: build, seed, tick, peers and replay. An agent or the editor can list, attach to, pause or fork any of them.

Limit: cloud sessions can't reach a hub on your Mac. Until M2 adds a hosted hub, the workers building the engine coordinate through GitHub issues and PRs.

## Repo layout

```
crates/sim/      math ecs ugas physics spatial script replay net
crates/present/  gpu render audio ui input
crates/author/   protocol hub mcp cook blocks
apps/            kepler (CLI + headless)  player  editor
sdk/             Rust script SDK
blocks/          reusable blocks
games/arena/     vertical slice game
gates/           lints, golden hashes, budgets, vendored UGAS corpora
xtask/           gate, train, golden commands
docs/            architecture, decision records, worker guide
```

A **block** is a folder with `block.toml`, `KB.md` (knowledge for agents), UGAS data, scripts, assets and playtests. Adding one copies it into the game, so you can edit it. It records its origin, so upstream updates arrive as a three-way merge.

## Milestones

### M0. Foundation (I build this here, with fresh agents to review and fix)

1. Physics trial, Jolt against Rapier, as described under "Physics". The Linux x64 run needs a pushed branch with a small CI job.
2. Tag current `main` as `legacy-cpp`. Remove all old code. After the first merge, close PRs 18 to 26 and issues 1 to 12 with a short comment. Branches stay.
3. Rust workspace, `AGENTS.md`, `CLAUDE.md`, license, README, architecture doc.
4. `kepler-math`, `kepler-ecs`, snapshots and state hash.
5. `kepler-protocol`: types shared by hub, editor, replay and scripts. Workers need these fixed before they start.
6. `cargo xtask gate`, the CI workflow and the merge train.
7. Setup scripts for the two cloud environments, caches, and measured times against the budgets.

What gets replaced: `engine/`, `editor/`, `tests/`, `docs/`, `CMakeLists.txt`, `README.md`, `.gitignore` and both files in `.github/workflows/`.

What gets reused:
- The UGAS schemas, conformance corpora and arena sample from [jbltx/UGAS](https://github.com/jbltx/UGAS), vendored at draft.37.
- The bake-off's wasm host and task grader, as the start of `crates/sim/script` and its tests.

The only change made so far outside the scratchpad is the `wasm32-unknown-unknown` target on the stable Rust toolchain.

### M1. Vertical slice (up to 4 cloud sessions at a time)

| Wave | Lane | Done when |
|---|---|---|
| 1 | UGAS runtime | All core (243), engine (133) and behavior (108) scenarios pass, plus schema and normalization |
| 1 | Physics and spatial queries | Hashes match on native and wasm, and after restore at any tick |
| 1 | Script ABI, cook step, SDK | An `ExecCalc_*` gives equal results in every build we ship, web included |
| 1 | Hub and MCP | Two scripted agents conflict, resolve and merge. Playtests fork a warm world. |
| 2 | Replay, playtest CLI, analysis | `why`, `diff` and `branch` work on arena |
| 2 | Renderer and player | Arena runs on macOS and in a WebGPU browser |
| 2 | Editor | Viewport, inspector, session list, replay scrubber |
| 3 | Arena game and integration | Acceptance demo below passes |

**Acceptance demo.** Two real agent sessions author arena at once through the hub. One tunes the fireball while the other adds a lava block, and they conflict on purpose. The result merges. You play it, natively and in a browser. The replay gives identical hashes on both.

### After M1

| Milestone | Contents |
|---|---|
| M2. Breadth | Hosted hub, block registry, audio, animation, ragdoll, game UI (2D and 3D), action sets and remapping, post-processing, NPC behavior and perception, LLM-driven agents with journaled decisions |
| M3. Multiplayer | Client-server with UGAS prediction, then peer-to-peer rollback through a relay |
| M4. Platforms | Windows, Linux, Android and iOS packaging, web editor, wasm64 |

I'll plan each one when we reach it. LLM calls are never deterministic, so the replay journal records their answers as inputs.

## Autonomous development

Four roles. Nobody reviews or fixes their own work.

| Role | Who | Does | Never does |
|---|---|---|---|
| Coordinator | This session | Splits work into GitHub issues with owned paths and "done when" checks. Starts the other roles, orders merges, handles integration. | Write lane code, fix review findings |
| Worker | One cloud session per lane | Writes the code and tests, opens small PRs, then stops | Review, or fix review findings |
| Reviewer | `codex review`, new run each round | Posts findings on the PR, ranked by severity | Change code |
| Fixer | A new cloud session each round, on the PR's branch | Handles that round's findings, then exits | Request or wait for another review |

**Review loop, per PR:**
1. The worker's PR has green gates. The coordinator starts a review.
2. If nothing above P3 is left, the PR goes to the merge train.
3. Otherwise the coordinator starts a fresh fixer. Its brief holds only the PR, the issue, the findings and the worker guide. It gets no history from the worker or from earlier fixers.
4. The fixer checks each finding against the code. It fixes the valid ones with a test and answers the wrong ones with a reason. It then runs the gates, pushes, replies to every thread and resolves it.
5. Back to step 1 with a new review. After ten rounds I stop and ask you.

A finding outside the PR's scope becomes a GitHub issue, linked from the PR.

**Fixers also handle merge train failures.** A PR that the train drops, for a red gate or a conflict it can't resolve, gets a fresh fixer with the failing log. The fixed PR is reviewed again before it returns to the train.

**Path ownership.** Two workers never own the same path. A fixer inherits the paths of its PR, and only one agent writes to a branch at a time. A change to `kepler-protocol` is its own PR and merges first. The limit of 4 parallel sessions counts workers and fixers together, and fixers go first so that open PRs finish.

**Gates on every PR** (Linux): format, clippy, determinism lints, tests, UGAS corpora, hash comparison between x64 and wasm32, dependency and license check. A bug fix must include a test that fails without it.

**Gates on the merge train:** the same set on the combined batch, plus replay goldens and performance budgets. **Nightly:** Windows, Linux arm64, mutation testing on `sim` crates, fuzzing. **On this Mac:** arm64 hashes and rendered image comparison, which I run at each wave end.

**Workers can't weaken the gates.** The train refuses a PR that touches `gates/`, `.github/` or a golden file unless you added the `gate-change` label.

**Merge train** (`xtask train`, a GitHub Action that runs one at a time):
1. Take the green, reviewed PRs and order them by dependency.
2. Combine them in a batch on top of `main` and run the full gates once.
3. If green, fast-forward `main`. Never force-push. **Since then:** `main` has a ruleset that requires a PR, so the train opens one for the tested batch first.
4. If red, bisect, drop the culprit, start a fresh fixer on it with the log, and merge the rest. **Since then:** the rest gets a train of its own on a new machine, because the bisection ran the culprit's code.
5. For text conflicts, regenerate lockfiles and generated files. Send anything else to a fresh fixer.

**What the train trusts.** A job without PR code picks the PRs and merges them into one commit. A read-only job runs the gates on it. A third job, which can write but runs no PR code, lands that commit and no other: it knows the hash from the first job.

What is left for reviews, because no split of jobs can stop it:
- Code in a PR can make its own tests pass.
- It can blame another PR of its batch when the gates fail. That costs the other PR a retry.
- It could take the test job's runner token and leave a bad build cache for later test jobs. The nightly build without a cache can show that.

**If `main` moves while the train runs.** The train pushes the tested commit without force. That fails if `main` has anything the commit doesn't, and then the next train starts. So does it if a PR of the batch changed.

GitHub's docs [ask for an open PR](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/managing-rulesets/available-rules-for-rulesets#require-a-pull-request-before-merging) and don't say if a push of its commit is fine. We haven't seen a real run yet. If GitHub refuses the push, the train checks `main` again and lets GitHub merge the PR. That leaves a gap of a few seconds, because [a merge](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request) can't check `main`. If the owner merges right then, an untested combination lands. The train then fails and starts CI on `main`.

You can close this gap: in the ruleset `main`, add "Require status checks to pass" with the check `gate`, and turn on "Require branches to be up to date before merging". Your own PRs then need a green `gate` and the latest `main` too. GitHub's merge queue would also do it, but it needs a repo [owned by an organization](https://docs.github.com/en/repositories/configuring-branches-and-merges-in-your-repository/configuring-pull-request-merges/managing-a-merge-queue), on Enterprise Cloud if private.

**A limit of the bisection.** It finds a PR that breaks the ones before it, and doesn't check whether a later PR repairs that. So it can refuse #2 in "#1 and #2 only work with #3". Nothing untested lands. #2 passes once #3 is on `main`: set `review` on it again. `Depends on` avoids this.

Batching also saves CI minutes, which are metered on a private repo. One weakness: branch protection may not be available on your plan for a private repo. The train is then a convention, not a lock.

## Caching and warm projects

Rule: a fresh agent, never a cold machine.

**Cloud sessions (workers and fixers).**
- A setup script installs the pinned toolchain, fetches crates and prebuilds the dependencies, Jolt included. Claude's cloud [snapshots the disk after setup](https://code.claude.com/docs/en/cloud-environments), and later sessions start from it.
- The snapshot is only kept if setup takes less than about five minutes, and it lasts about two days. Machines have about 4 CPUs, 16 GB of RAM and 30 GB of disk.
- So we use two environments. `kepler-sim` has Jolt and the script host. `kepler-present` adds wgpu and egui.
- If prebuilding takes too long, a job on `main` publishes a warm seed: the compiled dependencies, keyed by toolchain, lockfile and target. Setup downloads it instead.
- A daily scheduled check keeps both snapshots fresh, so no worker pays for the rebuild.

**CI.** `main` writes the caches, PRs only read them. We build Jolt from source once per version and store it. The repo gets [10 GB of cache by default](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching), so we keep one cache per target and drop old ones.

**This Mac.** Two warm worktrees with their own build folders, reset to the branch under test instead of created each time. Two builds never share a folder at once.

**Code layout for fast builds.** Small crates. `sim` crates never depend on wgpu, egui or wasmtime. Development builds optimize dependencies only, with no link-time optimization.

**Skip work that can't change.** The engine is deterministic, so a playtest with the same engine, content, scripts, seed and inputs gives the same result. Its result is stored under a hash of those inputs, and gates reuse it. PRs run only the crates and playtests they affect. The merge train runs everything, reusing stored results.

**Caches must not hide bugs.** Every night one build runs without any cache and compares its state hashes with the cached builds. A mismatch blocks the train.

**The same idea for games.** The hub keeps loaded worlds in memory. An agent's playtest forks one instead of starting an engine and importing assets. Cooked assets and compiled scripts are stored by content hash and shared by all sessions.

| Time budget | Target |
|---|---|
| New cloud session to first test result | 60 s |
| Edit to test result in one `sim` crate | 10 s |
| PR gates | 5 min |
| Merge train batch | 10 min |
| Hub playtest start | 100 ms |

These are targets, not measurements. M0 measures them, and `cargo xtask timings` reports them on each PR. A regression over 20% needs a reason in the PR.

## What I need from you

1. Connect `jbltx/kepler` to Claude cloud sessions before M1 starts. Create the two environments and paste in the setup scripts I give you. The default network access is enough for crates.io, npm and GitHub.
2. Keep about 20 GB free on this Mac, because I still build and check rendering here. It had 33 GB free at the last check.

## Verification

M0 is done when these pass here and in CI:

```bash
cargo xtask gate            # every PR gate, locally
cargo xtask hash-compare    # physics scene, native vs wasm32, 10,000 ticks
cargo xtask train --dry-run # merge order and batch, no push
cargo xtask timings         # build and test times against the budgets
```

I also open one PR that breaks a determinism rule, one that edits a golden file and one clean PR. The first two must be refused and the third must merge by itself.

M1 is done when the acceptance demo passes and `cargo xtask gate --full` is green. I then stop and show you.
