# 10. One agent owns a PR until it merges

Date: 2026-12-30. Status: proposed by the owner.

## Question

With [decision 0009](0009-agent-pipeline.md), a PR passes through several hands: a worker opens it and stops, the coordinator reviews it, the dispatcher starts a fixer for a P1 or a red gate, another for a conflict, and the coordinator sets `review`. Each handoff waits for somebody to notice it. Most of a PR's time goes to those waits, not to work. How can a PR reach `main` with fewer waits?

## Decision

**The agent that writes a PR owns it until it merges.** The dispatcher starts one owner per `ready` issue and keeps it running until its PR merges or is closed.

The owner:

1. Writes the change and its tests, runs the quick checks and opens the PR.
2. Runs the review once, with the reviewer model of AGENTS.md, on its own diff (`codex review --base origin/main`), and posts the record. The reviewer is another model, so the review stays independent of the author.
3. For each P0 and P1 that holds, starts a fixer: a fresh subagent with no context but the finding and the PR. Answers a finding that is wrong with a reason. Opens one issue for the P2 and below.
4. Keeps the PR mergeable: merges `main` when the PR is behind, and fixes `gate` when it fails, as long as the PR is open.
5. Never merges, and never sets a status.

**The pipeline merges.** `pipeline.yml` sets the status `review` on the head when its review record is valid and each P0 and P1 has a reply, and turns on auto-merge. GitHub merges when `gate` passes. A new head gets `review` again in the same way.

**The coordinator keeps** what needs judgment or the owner's machine:

- A render PR gets the label `needs-bench`, and the pipeline holds its `review` until the coordinator removes the label after measuring it on a real graphics card.
- A looser gate still needs `gate-review` from a reviewer who didn't write the PR.
- Planning, issues, the order of work, and `blocked`.

**The dispatcher gets simpler.** It starts owners, restarts one that crashed with the same PR, and tells owners when `main` moves. It no longer starts fixers or merge fixers: `needs-fix` and `needs-merge` stay as labels, for the owner and for people to see.

## Why

- One agent remembers the PR, so no handoff loses context, and nobody has to notice that it's done.
- The review stays independent: another model reviews, and a fresh fixer handles each serious finding.
- No step waits for the coordinator, except a bench or a loosening.

## Cost

An owner stays alive while CI runs, which holds a slot of the machine. `cargo xtask room` still decides how many run. An owner that waits only for CI uses no CPU.
