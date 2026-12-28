# Guide for agents

Kepler is a deterministic game engine. Read [docs/architecture.md](docs/architecture.md) first, then the issue you were given.

## Commands

```bash
cargo xtask gate                 # every PR gate, CI runs it for you
cargo test -p kepler-ecs         # one crate, while you work
cargo xtask rules                # the rules that need no build
cargo xtask hash-compare         # state hashes: native, wasm32 and golden
cargo xtask room                 # is there room for one more worker here?
cargo xtask update 12            # merges main into the branch of PR 12, and of the PRs it needs
cargo xtask tidy                 # removes the checkouts of agents whose PR is merged
```

## Rules for `crates/sim`

These crates hold game state. The same inputs must give the same bits on every platform.

- No `HashMap` or `HashSet`. Use `BTreeMap`, or a `Vec` with a fixed order.
- No clocks, OS randomness, threads, files or network, and no questions about the machine, such as `Path::exists`, `env::current_dir` or `process::id`.
- No `f32::sin`, `powf`, `mul_add` and the like. Use `kepler-math`.
- No NaN in state. Writing one is an error that names the system.
- State lives in the world, never in a cache that a snapshot misses. Use a `const`, not a `static`: the gate refuses each `static` that isn't in `gates/rules/exceptions.txt`.
- No dependency on wgpu, egui or wasmtime in a default build.

`crates/present` reads snapshots and sends inputs. It never writes state.

The gate changes your lines here in small ways, and a test must fail each time. If no test can, add the mutant to `crates/sim/equivalent-mutants.txt` with the reason. That loosens a gate, so it needs the status `gate-review` (see below), not a label.

## Rules for tests

- No `thread::sleep` in test code, in any crate: a busy machine turns such a test red. Wait for the event itself, such as a message in a channel. `cargo xtask rules` refuses each sleep that isn't in `gates/rules/exceptions.txt`.

## Rules for a change

- Stay inside the paths your issue names. Something else is broken? Open an issue.
- A bug fix comes with a test that fails without it.
- Keep PRs small. One topic each.
- A change to `kepler-protocol` is its own PR and merges first.
- Don't touch `gates/`, `.github/`, `xtask/`, `.cargo/`, `rust-toolchain.toml`, a `clippy.toml` or a golden file. The merge train refuses the PR unless the owner added the `gate-change` label after your last commit. Never add that label yourself.
- State hashes changed on purpose? Run `cargo xtask golden`, say why in the PR, and ask the owner for the label.
- Never force-push `main`, and never merge your own PR. The train merges.

## How to describe a change

The train checks both, so a PR without them is refused. It looks for the change file only once the PR is ready, and compares the PR with `main` and the PRs that merge before it. A new title during a train starts the next one.

**The PR's title** is a conventional commit, such as `fix(ecs): keep the row order`. It becomes the commit title on `main`. Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`, `style`, `revert`. A `!` before the colon means that it breaks something. Write your commits the same way.

**A change file** is needed for `feat`, `fix`, `perf` or `!` if the PR changes `crates/`. Add `.changeset/<any-name>.md`, one per PR and also in a stacked one, written for somebody who uses the engine:

```markdown
---
default: patch
---

# Rows keep their order after a restore
```

Write `major`, `minor` or `patch` there. `default` is the whole engine: all crates share one version. Keep the change files of other PRs, also of those below yours in a stack, unless you revert the change. At a release, [`knope`](https://knope.tech) turns these files into `CHANGELOG.md` and the next version.

## How a PR merges

1. Before you push, run the quick checks: `cargo fmt --all --check`, `cargo xtask rules`, and Clippy and the tests of the crates you changed and of those that directly use them. CI runs the full `cargo xtask gate`. The check is named `gate`. Whoever pushed waits for it, and fixes it if it fails.
2. A reviewer posts findings once, while CI runs. A P0 or P1 holds the PR back until a fixer has handled it. P2 and below don't: they go into a follow-up PR. Docs and small fixes need no review. There is no second round: the gates carry the weight, and they get stricter after each PR (see [#122](https://github.com/jbltx/kepler/issues/122)). A gate measured against `gates/baselines/` may not get worse.
3. The coordinator sets the commit status `review` on the last commit. A new commit needs a new one:
   `gh api repos/jbltx/kepler/statuses/<sha> -f state=success -f context=review`
   The status alone isn't enough: the PR also needs a review on record, as described below.
4. The train tests all ready PRs together on top of `main` and merges what passes as one squashed commit. It then closes your PR, with a link to that commit, and the issues that your description closes. If it refuses yours, the status `train` says why. A PR that broke the gates there stays out until it has a new commit, or until the coordinator sets `review` again to retry it.

**The review on record** is one of these. Without it, the train refuses the PR.
- A comment on the PR that starts with `Review round`. It marks each finding `[P0]` to `[P3]`, or says `No findings`. Only comments of the owner, or of an account that set the PR's `review` status, count.
- A line `No review: <reason>` in the PR's description. That works only for docs, tests, or a `fix` that changes at most 20 other lines, none of them in `crates/sim` or a file that needs the owner's label. It never works for a title with `!`.

PRs that the train opens itself don't need one.

**A looser gate** fails CI, for example a new exception, an equivalent mutant, a higher budget or a new golden file. A reviewer who didn't write the PR judges only whether the gate gets weaker for a good reason. If so, the coordinator sets the status `gate-review` on the last commit, then runs the gate again, because a status doesn't start CI:
   `gh api repos/jbltx/kepler/statuses/<sha> -f state=success -f context=gate-review && gh run rerun <run-id> --failed`
CI counts it only from the owner or this repo's bot, and never for a fork.

The train starts after CI and after a `review` status. After anything else, such as a late label, a late review comment or a draft that is now ready, set `review` again.

The train leaves PRs without the label to the coordinator, who can merge those that only change `xtask/` or docs with `gh pr merge --auto --squash`. Only the coordinator turns auto-merge on: it doesn't look at the label.

**A PR that conflicts with `main`** gets no CI. Run `cargo xtask update <number or branch>`. It merges `main`, makes `Cargo.lock` again and keeps the lines that both sides added to the root `Cargo.toml`. If anything else conflicts, it names the files and pushes nothing: merge those by hand. For a stack, name the top PR. Its branches are updated from the bottom up.

Put `Depends on #12` in the description if another PR must merge first. If your branch contains that PR's commits, merge `main` into it afterwards: a squash gives them a new commit. Changes to `.github/workflows/` are merged by the owner, because GitHub doesn't let a workflow push them.

## Roles

| Role | Does | Never does |
|---|---|---|
| Worker | Writes code and tests, opens a PR, stops | Review, or fix review findings |
| Reviewer | Posts findings ranked by severity | Change code |
| Fixer | Handles one round of findings on one PR, then exits | Request or wait for another review |
| Coordinator | Splits work, starts the others, orders merges | Write lane code, fix findings |

**If you are the coordinator.** Run `cargo xtask room` before you start a worker or fixer on this machine. If that one gets its own `CARGO_TARGET_DIR`, set the same for `room`. If it says no, wait until another one ends. Don't stop one that runs.

Run `cargo xtask tidy` after a merge. It removes the checkouts of finished agents, with their build folders, and says why the others stay. If the disk is still too full, tell the owner which build folders `room` lists. Don't delete one by hand.

The gates wait until few enough others run on this machine, so a quiet gate may be waiting. Leave it alone.

**If you are a fixer.** Check each finding against the code first. Fix the valid ones, with a test. Answer the wrong ones with a reason. Run the quick checks, push, reply to every thread and resolve it. Then wait for CI. A finding outside the PR's scope becomes an issue, linked from the PR.

## Writing

Short, plain sentences in docs, PRs and comments. A comment says why, not what.
