# Architecture

## Two worlds

`crates/sim` holds the simulation. Its state changes only when a tick runs, and a tick depends only on the state before it and that tick's inputs.

`crates/present` holds rendering, audio, input and UI. It reads snapshots and sends inputs. It can drop frames, run at any rate or not run at all, and the simulation gives the same result.

`crates/author` holds the tools around them: the protocol, the hub and the content pipeline.

```
inputs ──► sim: tick ──► state ──► snapshot ──► present
              ▲            │
              └────────────┘        state hash per tick ──► replay, gates
```

## Layout

```
crates/sim/      math ecs ugas physics spatial script replay net
crates/present/  gpu render audio ui input
crates/author/   protocol hub content cook blocks
apps/            kepler (CLI, MCP server and headless)  player  editor
sdk/             Rust script SDK
blocks/          reusable blocks
games/arena/     the vertical slice game
gates/           lints, golden hashes, budgets, vendored UGAS corpora
xtask/           gate, train, update, hash-compare, timings
deploy/          a container for the hub
docs/            this file, the plan, decisions
```

A folder appears when its first crate does.

## Determinism contract

| Topic | Rule |
|---|---|
| Numbers | UGAS values are `f64`. Physics and transforms are `f32`. Only `kepler-math` provides sin, pow, min, max and similar, from the pure Rust `libm`. No fused multiply-add. |
| NaN | Never enters state. Writing one is an error that names the system. |
| Time | A fixed 60 Hz tick. UGAS events due between two ticks run in due-time order inside the tick. |
| Random | `ugas-pcg32-v1`, with named streams saved in state |
| Order | Iteration order is part of the state. A snapshot restores it exactly. |
| Threads | One world runs on one thread. Other cores run other worlds. |
| Scripts | Script state lives in the world. A script has at most 16 MiB of memory: `memory.grow` gives -1 at the same page everywhere. CI compares each script as wasm and as native code. |

The gates check this with lints and by comparing state hashes between Linux x64, macOS arm64 and wasm32.

## Gates

`cargo xtask gate` runs every PR gate. CI runs its three parts at the same time, each on a machine of its own: `checks`, `tests` and `mutants`. `cargo xtask gate --part tests` runs one of them. The check `gate` passes only if all parts pass. A new gate goes into the part that builds the same things. The train runs all parts but the mutants on one machine, on the merged result.

**The build cache.** It holds the dependencies, one cache per part. Only CI on `main` writes the one that PRs read, and only if there is none for this `Cargo.lock`. The train starts that run after it merges a new `Cargo.lock`, because GitHub doesn't start CI for what a workflow merges. Until the run ends, PRs build the new dependencies themselves.

**Rules.** `cargo xtask rules` needs no build. It refuses `static` and hidden lints in `crates/sim`, and `thread::sleep` in the tests of any crate, unless `gates/rules/exceptions.txt` lists the place with a reason. In `gates/` it refuses `env!("CARGO_MANIFEST_DIR")`: checkouts can share a build folder, and a gate would then test the files of another one.

**Dependencies.** `cargo xtask licenses` refuses a dependency whose license isn't in `gates/rules/deny.toml`, and one that doesn't come from crates.io. If a PR changes the versions in `Cargo.lock`, it also looks up the new ones in the [list of known security problems](https://rustsec.org). A problem that somebody reports today in an old dependency fails only the nightly run, not every PR.

**The web page.** The part `checks` lints the code that only a browser runs, builds the page of the player, and plays arena on both sides: as wasm in Node and natively. The states and replays must be the same.

**Baselines.** Some gates measure a number per crate and keep `main`'s numbers in `gates/baselines/<gate>.json`. A PR fails if a number gets worse than that, beyond a small tolerance for noise. A new crate passes and starts at its first number.

Baselines only get stricter. After a merge, the train writes the numbers that got better, through a PR of its own that changes nothing else. Only the owner makes one looser, in a PR with the label `gate-change`.

| Gate | Number | Better | Tolerance |
|---|---|---|---|
| `coverage` | Line coverage from the tests, without the code in `tests/` | Higher | 0.5 points |

**Mutants.** This part changes the lines of `crates/sim` that a PR touches in small ways, such as `<` to `<=`. A test must fail with each change. The part gets about 2 minutes on CI. If a PR has more mutants than that, it checks some from each file, always the same ones, and prints how many it left out. CI minutes are paid, so the nightly run checks a seventh of `crates/sim` each night, about 300 mutants. We estimate 30 to 60 minutes on CI for that. Each mutant gets its turn once a week, so a gap that the gate left out is found within a week. `cargo xtask mutants --part <0-6>` runs the same part by hand. The train skips the part, because each PR's own gate ran it. A mutant that changes nothing a test could see goes into `crates/sim/equivalent-mutants.txt` with a reason, which the reviewer checks.

## Merge train

The train merges only through a pull request. It never pushes to `main`.

`main` only takes squashed commits, so a batch becomes one commit with exactly the files that passed the gates. GitHub shows the PRs of a batch as closed, not as merged. Their status `train` names the commit. If the train can't close one, the next train does. If somebody pushed to a PR in the meantime, it stays open or opens again.

**Each PR has a review on record.** The status `review` only says that the coordinator is done. So the train also looks for a comment with the review, or for a `No review: <reason>` line on a small change. [AGENTS.md](../AGENTS.md) has the format. The repository is public, so comments of strangers don't count.

**What CI just tested isn't tested again.** CI tests a PR merged into `main`. The job `gate` leaves a note on its check that names that merge commit. If the batch would land the same files, the train merges it without a test. That works for one PR, or for a stack, while `main` stays the same. `gates/baselines/` may differ if the numbers that CI measured hold the new baselines too. A batch that changes a protected file is always tested. The numbers of CI also make the baselines stricter.

**A change of the gates is tested with its own gates.** If a PR in the batch changes `xtask/` and has the owner's label, the train builds `xtask` from the batch and runs those gates. Otherwise a new rule could never land together with its exceptions. The train only takes their pass or fail. Which PRs may merge, and which one broke a batch, is decided by the `xtask` of `main`.

**A refusal is checked twice.** The train posts it minutes after it chose the PRs. So it looks at each refused PR again first, and says nothing if a label, a review or a green `gate` came in between. If the PR is ready now, the next train starts.

**A gap of a few seconds stays.** The train checks `main` right before it merges, but [GitHub's merge](https://docs.github.com/en/rest/pulls/pulls#merge-a-pull-request) compares only the PR's commit, not `main`. If the owner merges something in between, `main` gets a combination that nobody tested. The train sees this after the merge, fails, and starts CI on `main`.

**Required checks.** From M1 on, the ruleset `main` requires `gate` and `review` on the last commit of a PR. The train sets both on its own commit, because it tested that commit and all PRs in it were reviewed. The owner can also close the gap above: turn on "Require branches to be up to date before merging". Each PR merged by hand then needs the latest `main` first.

## Why our own ECS

A rollback restores a snapshot and runs on. If rows come back in another order, systems visit them in another order and the hashes split. General-purpose ECS crates don't promise row order across a restore, so `kepler-ecs` is small and makes that its first rule.
