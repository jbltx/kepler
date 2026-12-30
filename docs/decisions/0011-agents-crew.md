# 11. GitHub Apps run the agents: agents-crew

Date: 2026-12-30. Status: accepted by the owner. Supersedes [0009](0009-agent-pipeline.md) and [0010](0010-pr-owners.md) role by role, as each one moves.

## Question

[Decision 0009](0009-agent-pipeline.md) put the agent pipeline in this repository: `cargo xtask agents`, its settings and briefs, and a coordinator who sets statuses by hand. That is engine code about something else than the engine, and the coordinator is still a wait on every PR. Claude Ship (Code Review, PR Steward, Approvals) does this as a product, but it isn't offered for a personal repository. How do we get the same without keeping it in Kepler?

## Decision

**Four GitHub Apps from a separate private repository, `jbltx/agents-crew`, with agents on our machines.**

| App | Does |
|---|---|
| `agents-crew-review` | Reviews a PR in rounds, with another model than the author's, until a round finds no P0 to P2 (at most 10, then `blocked`), and posts a record per round as AGENTS.md asks. Judges gate loosenings and sets `gate-review`. |
| `agents-crew-steward` | Works on `ready` issues and fixes red CI, conflicts and P0/P1 findings. Never merges. |
| `agents-crew-approvals` | The check `approvals`: hard limits wait for the owner, loosenings for the review app. The check `bench` of render PRs. |
| `agents-crew-planner` | Labels `ready` the `planned` issues whose GitHub dependencies are closed. Plans an epic labelled `plan`. |

- A Cloudflare Worker hears each app's webhooks, checks who sent them and starts jobs in the private repository. Runners on the agents' VM pull them. A fork can't reach them, because they belong to a private repository.
- Kepler keeps two files, read from `main` only: [.github/agents-crew.yml](../../.github/agents-crew.yml) (which roles are on, briefs, commands) and [.github/approvals.yml](../../.github/approvals.yml).
- Agents run in `hc` terminals, so herdr shows them.
- Bench jobs run on the owner's Mac under a user of their own, with no agent: a fixed build-and-measure loop. A scene fails when its median is more than 3 % and more than 0.05 ms slower.

## How it moves

One role at a time, in this order: approvals, review, bench, steward, planner. Each move is a PR that lists the role in `roles` and takes it out of `agents/dispatcher.toml`, or out of what the coordinator does by hand. The owner updates branch protection in the same step. Once the last role has moved, `cargo xtask agents`, its settings and the service go away, and so does `in-progress`.

`cargo xtask room` stays: each job asks it before it starts. The gates stay as they are.

## Alternatives

- **Claude Ship.** It isn't offered for a personal repository.
- **claude-code-action on GitHub's runners.** It is free on a public repository, but the machines are small and its jobs can't reach the VM's caches.
- **Keep 0009 and harden it.** It keeps a dispatcher and a coordinator's checklist in the engine.
