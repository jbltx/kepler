# 9. The agent pipeline lives in the repository

Date: 2026-12-29. Status: accepted by the owner.

## Question

Agents build Kepler, and a coordinator starts them, reviews their PRs and merges. Until now the coordinator ran that loop with scripts in its own session: lists of workers, watchers that fire once, waits chained by hand. PRs got stuck (a conflict after approval, a red gate nobody saw), workers sat finished and unnoticed, and the VM ran with one worker while work waited. Nothing of it was versioned, tested or reviewed. How should the pipeline work so that nothing gets stuck or forgotten?

## Decision

**GitHub holds the state. Actions do what needs no agent. A dispatcher in this repository starts agents.**

### State: labels on issues and PRs

| Label | On | Means | Set by |
|---|---|---|---|
| `ready` | issue | Work an agent may start | the coordinator or the owner |
| `in-progress` | issue, PR | An agent works on it; a comment names the agent | the dispatcher |
| `needs-review` | PR | The head has no review record | Actions |
| `needs-fix` | PR | `gate` failed on the head; a comment names the part | Actions |
| `needs-merge` | PR | It conflicts with `main` and a clean merge wasn't possible | Actions |
| `blocked` | issue, PR | Needs a decision of the coordinator or the owner; a comment says which | anyone |

No list outside GitHub decides what runs.

### Actions, on events only

No scheduled workflows: GitHub runs them late, skips them under load and turns them off in a quiet public repository.

- **After each push to `main`, and when `main`'s CI ends:** every open PR into `main` that is behind gets `main` merged in when that merge is clean (`cargo xtask update`, pushed with the repository's bot token). A real conflict gets `needs-merge` and a comment naming the files. This replaces the conflict check of #680.
- **When `gate` ends on a PR:** failing sets `needs-fix` with the failed part, passing removes it.
- **On each push to a PR:** a head without a review record (see AGENTS.md) gets `needs-review`, which the record removes.

### The dispatcher: `cargo xtask agents`

It runs as a service on the agents' machine (systemd on the Bokken VM), not in anybody's session. Each pass it reads the labels and:

- starts a CI fixer for `needs-fix`, a merge fixer for `needs-merge`, a reviewer for `needs-review`, and workers for `ready` issues up to a target count that the machine's disk and cores allow (`cargo xtask room`);
- labels what it started `in-progress` and comments the agent's name, so nothing starts twice, even after a restart;
- stops an agent past its timebox (90 minutes) and asks it to push what works and list the rest;
- tells running agents when `main` moves, so they merge it before their next push;
- removes the checkouts and build folders of finished agents (`cargo xtask tidy`);
- marks `blocked` what an agent couldn't finish and why.

The briefs it hands agents are files in this repository (`agents/briefs/`), reviewed like code. It starts agents with the same harness the coordinator used (`hc`), and the harness is configurable.

### What stays with people

The coordinator judges loosened gates (`gate-review`), decisions and plans, benchmarks on a real GPU until a GPU runner exists, and talks with the owner. The owner decides what this page lists as theirs: licenses, ports, spending, releases.

## Alternatives

- **The coordinator's scripts, made sturdier.** They still live in one session, die with it, and nobody reviews them.
- **Everything in GitHub Actions.** Actions can't reach the agents' machine, which has no inbound access, and an agent session is longer than a job should be.
- **Requiring PRs to be up to date before merging.** Each merge to `main` would make every other PR rerun CI before it can merge. Merging `main` in automatically when it's clean gives most of the safety without the wait.
