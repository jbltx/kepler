# Guide for agents

Kepler is a deterministic game engine. Read [docs/architecture.md](docs/architecture.md) first, then the issue you were given.

## Commands

```bash
cargo xtask gate                 # every PR gate, CI runs it for you
cargo test -p kepler-ecs         # one crate, while you work
cargo xtask rules                # the rules that need no build
cargo xtask coverage --like-ci   # tests and coverage as CI measures them: no GPU, no sound card
cargo xtask hash-compare         # state hashes: native, wasm32 and golden
cargo xtask anim                 # how far the markers of each clip miss, such as sliding feet
cargo xtask room                 # is there room for one more worker here?
cargo xtask update 12            # merges main into the branch of PR 12, and of the PRs it needs
cargo xtask tidy                 # removes the checkouts of agents whose PR is merged
cargo xtask reviews --since 2026-12-29   # the review record of each merged PR, and the sums
```

## The engine holds no game

Read [decision 0012](docs/decisions/0012-genre-free-engine.md). These rules come first:

- **No genre or game specifics in `crates/`.** The engine gives general primitives, such as a camera whose controls are actions a game binds. Not a first-person view, rounds, heroes or a hit rule for one genre.
- **Game features are blocks.** A block is a KB plus any resource good for the engine, code included (`kepler-sdk` systems, documents, models, sounds, shaders, screens). Make it reusable by other projects.
- **A sample is a project of blocks** in `games/<name>`. Nothing of a sample leaks into `crates/` or `apps/`.
- **The player and the CLI are generic.** No command, flag or shortcut for one game.
- **Unsure? It's a block.** Your issue asks for a game feature in the engine? Say so on the issue and stop.

Once [#909](https://github.com/jbltx/kepler/issues/909) lands, `cargo xtask rules` refuses a dependency from `crates/` or `apps/` on `games/*` or `blocks/*`, and words that name one game or genre there. Until then, and after, a review counts a leak as a P1.

## Rules for `crates/sim`

These crates hold game state. The same inputs must give the same bits on every platform.

- No `HashMap` or `HashSet`. Use `BTreeMap`, or a `Vec` with a fixed order.
- No clocks, OS randomness, threads, files or network, and no questions about the machine, such as `Path::exists`, `env::current_dir` or `process::id`.
- No `f32::sin`, `powf`, `mul_add` and the like. Use `kepler-math`.
- No NaN in state. Writing one is an error that names the system.
- State lives in the world, never in a cache that a snapshot misses. Use a `const`, not a `static`: the gate refuses each `static` that isn't in `gates/rules/exceptions.txt`.
- No dependency on wgpu, egui or wasmtime in a default build.

`crates/present` reads snapshots and sends inputs. It never writes state.

The gate changes your lines here in small ways, and a test must fail each time. If no test can, add the mutant to `crates/sim/equivalent-mutants.txt` with the reason. That loosens a gate, so it needs the status `gate-review` (see How a PR merges).

## Rules for tests

- No `thread::sleep` in test code, in any crate: a busy machine turns such a test red. Wait for the event itself, such as a message in a channel. `cargo xtask rules` refuses each sleep that isn't in `gates/rules/exceptions.txt`.

## Rules for a change

- Stay inside the paths your issue names. Something else is broken? Open an issue.
- A bug fix comes with a test that fails without it.
- Keep PRs small. One topic each.
- A change to `kepler-protocol` is its own PR and merges first.
- Don't touch `gates/`, `.github/`, `xtask/`, `.cargo/`, `rust-toolchain.toml`, a `clippy.toml` or a golden file unless your issue names them.
- State hashes changed on purpose? Run `cargo xtask golden` and say why in the PR.
- Never force-push `main`, and never merge your own PR.

## How to describe a change

CI checks both, in `cargo xtask rules`: the title, and a change file among what the PR adds. It reads the title when it runs, so push again after a new title.

**The PR's title** is a conventional commit, such as `fix(ecs): keep the row order`. It becomes the commit title on `main`. Types: `feat`, `fix`, `perf`, `refactor`, `test`, `docs`, `build`, `ci`, `chore`, `style`, `revert`. A `!` before the colon means that it breaks something. Write your commits the same way.

**A change file** is needed for `feat`, `fix`, `perf` or `!` if the PR changes `crates/`. Add `.changeset/<any-name>.md`, one per PR and also in a stacked one, written for somebody who uses the engine:

```markdown
---
default: patch
---

# Rows keep their order after a restore
```

Write `major`, `minor` or `patch` there. `default` is the whole engine: all crates share one version. Keep the change files of other PRs, also of those below yours in a stack, unless you revert the change. At a release, [`knope`](https://knope.tech) turns these files into `CHANGELOG.md` and the next version.

## Screenshots

A change that shows on screen, such as a render, UI or animation change, puts pictures in `docs/screenshots/<topic>/` (Git LFS, see its [README](docs/screenshots/README.md)) and shows them in the PR body: before and after, or a split. Pictures help the reviewer, but numbers still decide.

## How a PR merges

1. Before you push, run the quick checks: `cargo fmt --all --check`, `cargo xtask rules`, Clippy of the crates you changed and of those that directly use them, and `cargo xtask coverage --like-ci`. The last runs all tests without a graphics card or a sound card, as on CI's machine, and fails if line coverage drops below `gates/baselines/`. CI runs the full `cargo xtask gate`. The check is named `gate`. Whoever pushed waits for it, and fixes it if it fails.
2. The app `agents-crew-review` reviews in rounds, while CI runs (decision 0011): another model than the author's, one thread per finding. A P0, P1 or P2 holds the PR back. A fixer handles them, and once every thread is answered, the app reviews again. The PR can merge once a round finds no P0, P1 or P2. After 10 rounds it gets `blocked`, and the owner decides. A P3 never holds a PR back. Docs and small fixes need no review. The gates still carry most of the weight, and they get stricter after each PR (see [#122](https://github.com/jbltx/kepler/issues/122)). A gate measured against `gates/baselines/` may not get worse.

   **The review record** is one comment per round on the PR, from an account that can write to the repository. Its first line is exactly this, then nothing or a `.` and more:

   ```
   Review (gpt-6.3-astra, low): P0 0, P1 1, P2 2, P3 0
   ```

   The model, the effort (`minimal`, `low`, `medium`, `high`, `xhigh` or `max`) and the number of findings at each level, also when it is 0. Post a record for each round, also for a clean one: a script counts them. Without a review, the description needs a line `No review: <reason>`. That works for docs and tests, or for a `fix` without `!` that changes at most 20 other lines, none in `crates/sim/`, `gates/`, `.github/`, `xtask/`, `.cargo/`, `rust-toolchain.toml` or a `clippy.toml`. A PR with only docs, or one that CI's own bot (`github-actions`) opened, such as stricter baselines, needs neither. The steward's PRs need a record like any other. `cargo xtask rules` checks the record of the PR that `KEPLER_PR_NUMBER` names.

3. `agents-crew-review` sets the commit status `review` on the head once a round finds no P0, P1 or P2. A fixer who thinks a finding is wrong says why in its thread: the next round reads the reply, and drops the finding or raises it again. The owner can accept a finding with `/crew accept` in its thread.
4. The coordinator turns on auto-merge: `gh pr merge --auto --squash`. GitHub merges the PR as soon as `gate` and `review` pass. Only the coordinator does this.

   A later merge can make the PR conflict with `main`. Then no CI runs and it never merges. The workflow `pipeline.yml` merges `main` into each PR that is behind, after each push to `main`, or labels it `needs-merge` (see Labels). Either way the new head needs `review` again.

In a stack, the coordinator sets `review` on a PR only once the PR below it has merged.

`main` doesn't need a branch to be up to date, so two green PRs can still break it together. CI runs on `main` after each merge, and is never cancelled there. The check `main-green` fails on every open PR while the newest run on `main` is red or still running. If `main` goes red, the coordinator fixes it forward first: the fixing PR gets the status `fix-forward` on its last commit, which lets its `main-green` pass:
   `gh api repos/jbltx/kepler/statuses/<sha> -f state=success -f context=fix-forward && gh workflow run main-green.yml`

After a merge, CI on `main` opens a `chore(baselines): stricter after #…` PR with the numbers that got better. It sets `gate` and `review` itself and merges by itself.

**A looser gate** fails CI, for example a new exception, an equivalent mutant, a higher budget or a new golden file. A reviewer who didn't write the PR judges only whether the gate gets weaker for a good reason. The app `agents-crew-review` does that on its own (`.github/approvals.yml`, decision 0011): it sets the status `gate-review` on the last commit when the reason holds. The owner can still set it by hand. The check `loosening` runs on that status and turns green, with no rerun of the gate:
   `gh api repos/jbltx/kepler/statuses/<sha> -f state=success -f context=gate-review`
CI counts it only from the owner or this repo's bot, and never for a fork.

**A PR that conflicts with `main`** gets no CI. Run `cargo xtask update <number or branch>`. It merges `main`, makes `Cargo.lock` again and keeps the lines that both sides added to the root `Cargo.toml`. If anything else conflicts, it names the files and pushes nothing: merge those by hand. Before it pushes, it runs rustfmt and Clippy of the crates the merge changed. CI measures coverage on the pushed merge. `--coverage` runs it before the push too, which can take half an hour. For a stack, name the top PR. Its branches are updated from the bottom up.

Put `Depends on #12` in the description if another PR must merge first. If your branch contains that PR's commits, merge `main` into it afterwards: a squash gives them a new commit. The coordinator's token may change `.github/workflows/`, so those PRs merge like the others.

## Labels

GitHub holds the state of the work, as labels ([decision 0009](docs/decisions/0009-agent-pipeline.md)). The workflow `pipeline.yml` sets the three `needs-` labels on events, and takes them away once they no longer hold.

| Label | On | Means | Set by |
|---|---|---|---|
| `ready` | issue | An agent may start on it | the coordinator or the owner. `pipeline.yml` too, after each push to `main`, once every PR that a line `Start after #<PR> merges` names has merged, on an issue that the owner or the bot opened. Once per issue, with a comment |
| `needs-review` | PR | No valid review record (see step 2 above) | `pipeline.yml`, on each push and record |
| `needs-fix` | PR | `gate` failed on the head. A comment names the parts | `pipeline.yml`, when CI ends |
| `needs-merge` | PR | It conflicts with `main`, and `cargo xtask update` couldn't settle it. A comment names the files | `pipeline.yml`, after each push to `main` |
| `P0`, `P1` | issue | Start first: a `ready` issue with one gets the next free agent slot | the coordinator or the owner |
| `blocked` | issue, PR | Needs a decision of the coordinator or the owner. A comment says which | anyone |

**The steward**, the app `agents-crew-steward` ([decision 0011](docs/decisions/0011-agents-crew.md)), starts the agents. It runs them as jobs on the agents' machine, one at a time per issue and its PR, once `cargo xtask room` agrees: a worker when the owner labels an issue `ready`, a CI fixer when `gate` fails, a merge fixer for `needs-merge`, a fixer for each review round with a P0, P1 or P2, and a fixer when the owner comments on a PR with a line `/crew fix` and the task. A `ready` issue waits for a free slot and keeps the label until it starts, `P0` first, then `P1`, then the oldest. It takes `ready` away when the worker starts. When an agent stops, it says on the issue or PR what came of it, or labels it `blocked` and says why. After 3 runs on one head or 20 on one PR, the steward labels the PR `blocked`. That limit counts the steward's runs; the 10 rounds count reviews. Its settings are in `.github/agents-crew.yml`, and the briefs it hands agents are in `agents/briefs/`: change them by PR, like code. It never merges and never sets a status. The old dispatcher, `cargo xtask agents`, is off and goes away soon.

A clean merge of `main` is pushed with a token of the app `agents-crew-steward`, so that CI runs on the new head. Without its secrets `CREW_STEWARD_CLIENT_ID` and `CREW_STEWARD_KEY`, `pipeline.yml` labels conflicts but pushes nothing.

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
