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
crates/present/  gpu render anim audio ui input
crates/author/   protocol hub content cook blocks
apps/            kepler (CLI, MCP server and headless)  player  editor
sdk/             Rust script SDK
blocks/          reusable blocks
games/           sample projects, each made of blocks (decision 0012)
gates/           lints, golden hashes, budgets, vendored UGAS corpora
xtask/           gate, ratchet, update, hash-compare, timings
deploy/          a container for the hub
docs/            this file, the plan, decisions
```

A folder appears when its first crate does.

**The engine holds no game** ([decision 0012](decisions/0012-genre-free-engine.md)). `crates/` and `apps/` know no game or genre. A game is a project in `games/`, and its features come from blocks: a KB plus any resource, code included. `cargo xtask rules` checks it once [#909](https://github.com/jbltx/kepler/issues/909) lands, and a review counts a leak as a P1.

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

`cargo xtask gate` runs every PR gate. CI runs its five parts at the same time, each on a machine of its own: `checks`, `tests`, `fuzz`, `benches` and `mutants`. `cargo xtask gate --part tests` runs one of them. The check `gate` passes only if all parts pass. A new gate goes into the part that builds the same things.

**The build cache.** It holds the dependencies, one cache per part. Only CI on `main` writes the one that PRs read, and only if there is none for this `Cargo.lock`. Until that run ends, PRs build new dependencies themselves.

**Rules.** `cargo xtask rules` needs no build. It refuses `static` and hidden lints in `crates/sim`, and `thread::sleep` in the tests of any crate, unless `gates/rules/exceptions.txt` lists the place with a reason. In `gates/` it refuses `env!("CARGO_MANIFEST_DIR")`: checkouts can share a build folder, and a gate would then test the files of another one.

**Dependencies.** `cargo xtask licenses` refuses a dependency whose license isn't in `gates/rules/deny.toml`, and one that doesn't come from crates.io. If a PR changes the versions in `Cargo.lock`, it also looks up the new ones in the [list of known security problems](https://rustsec.org). A problem that somebody reports today in an old dependency fails only the nightly run, not every PR.

**The web page.** The part `checks` lints the code that only a browser runs, builds the page of the player, and plays a project on both sides: as wasm in Node and natively. The states must be the same. `apps/player/web/browser.mjs` plays a project in a real browser: alone, live and joined. It needs a GPU or a Vulkan driver, so no gate runs it yet.

**Benchmarks.** `cargo xtask benches` builds the programs in `crates/sim/*/benches` as `cargo bench` does. Callgrind counts the instructions of each `bench_*` function, one call, without the setup around it. A count stays the same from run to run, also on a busy machine, which a time doesn't. Valgrind is a pinned version that xtask builds once, as Ubuntu's can't read some AVX instructions of Jolt. It runs on Linux only: elsewhere the gate passes and says so, except in CI. A new benchmark is a function `bench_<name>`, `#[inline(never)]`, that `main` calls once.

**Baselines.** Some gates measure a number per crate and keep `main`'s numbers in `gates/baselines/<gate>.json`. A PR fails if a number gets worse than that, beyond a small tolerance for noise. A new crate passes and starts at its first number.

Baselines only get stricter. After a merge, CI on `main` writes the numbers that got better, through a PR of its own that changes nothing else: `cargo xtask ratchet`. It sets `gate` and `review` on that PR, because these numbers were measured on that very tree, and turns on auto-merge. Only the owner makes one looser.

| Gate | Number | Better | Tolerance |
|---|---|---|---|
| `coverage` | Line coverage from the tests, without the code in `tests/` | Higher | 0.5 points |
| `benches` | Instructions of each `bench_*` function in `crates/sim/*/benches`, counted by callgrind | Lower | 5 % |

**Mutants.** This part changes the lines of `crates/sim` that a PR touches in small ways, such as `<` to `<=`. A test must fail with each change. The part gets about 2 minutes on CI. If a PR has more mutants than that, it checks some from each file, always the same ones, and prints how many it left out. CI minutes are paid, so the nightly run checks a seventh of `crates/sim` each night, about 300 mutants. We estimate 30 to 60 minutes on CI for that. Each mutant gets its turn once a week, so a gap that the gate left out is found within a week. `cargo xtask mutants --part <0-6>` runs the same part by hand. CI on `main` skips the part: the change is already in. A mutant that changes nothing a test could see goes into `crates/sim/equivalent-mutants.txt` with a reason, which the reviewer checks.

## How PRs merge

Each PR merges by itself, as one squashed commit. GitHub's merge queue needs an organization, so there is none. The ruleset `main` requires `gate` and `review` on the last commit of a PR. The coordinator sets `review` and turns on auto-merge, and GitHub merges once both pass. See [AGENTS.md](../AGENTS.md).

**A gap stays.** `main` doesn't require a branch to be up to date, so two PRs that pass alone can fail together. CI runs on `main` after each merge and shows it. A red `main` is fixed forward before anything else merges. The owner can close the gap with "Require branches to be up to date before merging", at the cost of a CI run per PR after each merge.

## Why our own ECS

A rollback restores a snapshot and runs on. If rows come back in another order, systems visit them in another order and the hashes split. General-purpose ECS crates don't promise row order across a restore, so `kepler-ecs` is small and makes that its first rule.
