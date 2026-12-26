# Guide for agents

Kepler is a deterministic game engine. Read [docs/architecture.md](docs/architecture.md) first, then the issue you were given.

## Commands

```bash
cargo xtask gate                 # every PR gate, run it before you push
cargo test -p kepler-ecs         # one crate, while you work
```

## Rules for `crates/sim`

These crates hold game state. The same inputs must give the same bits on every platform.

- No `HashMap` or `HashSet`. Use `BTreeMap`, or a `Vec` with a fixed order.
- No clocks, OS randomness, threads, files or network.
- No `f32::sin`, `powf`, `mul_add` and the like. Use `kepler-math`.
- No NaN in state. Writing one is an error that names the system.
- State lives in the world, never in a `static` or a cache that a snapshot misses.
- No dependency on wgpu, egui or wasmtime in a default build.

`crates/present` reads snapshots and sends inputs. It never writes state.

## Rules for a change

- Stay inside the paths your issue names. Something else is broken? Open an issue.
- A bug fix comes with a test that fails without it.
- Keep PRs small. One topic each.
- A change to `kepler-protocol` is its own PR and merges first.
- Don't touch `gates/`, `.github/` or a golden file. The merge train refuses the PR unless the owner added the `gate-change` label. Never add that label yourself.
- Never force-push `main`, and never merge your own PR. The train merges.

## Roles

| Role | Does | Never does |
|---|---|---|
| Worker | Writes code and tests, opens a PR, stops | Review, or fix review findings |
| Reviewer | Posts findings ranked by severity | Change code |
| Fixer | Handles one round of findings on one PR, then exits | Request or wait for another review |
| Coordinator | Splits work, starts the others, orders merges | Write lane code, fix findings |

**If you are a fixer.** Check each finding against the code first. Fix the valid ones, with a test. Answer the wrong ones with a reason. Run the gates, push, reply to every thread and resolve it. A finding outside the PR's scope becomes an issue, linked from the PR.

## Writing

Short, plain sentences in docs, PRs and comments. A comment says why, not what.
