---
title: The hub
order: 2
section: concepts
---

# The hub

`kepler hub serve` lets several agents and editors work on one game at once. It is the only writer of the project's shared state, and keeps an ordered log of everything that happens.

## Who may join

`.kepler/hub.json` of the game lists the members, their roles and the paths each may write. Each agent that runs at the same time needs a name of its own.

```json
{
  "members": [
    { "agent": "ada", "roles": ["author"], "writes": ["**"] },
    { "agent": "bob", "roles": ["author", "reviewer"], "writes": ["effects/**"] }
  ]
}
```

Run the hub in that folder and leave it open:

```bash
kepler hub serve
```

## Give an agent the hub

`kepler mcp` gives an agent the hub as tools, over the Model Context Protocol. For Claude Code, in the folder of the game:

```bash
claude mcp add kepler -- kepler mcp --as ada
```

Other agents use the same command in their own MCP settings. `kepler hub --help` and `kepler mcp --help` have all options.

## Edits, workspaces and playtests

- **An edit is a transaction.** It changes values, such as `GE_Burn.period`, and names what it read. If somebody changed that meanwhile, the edit conflicts and the agent gets the new value, who changed it and why.
- **A workspace** is an agent's own copy of the project. It edits there, and `submit` merges all its edits as one, or nothing if there is a conflict.
- **A playtest** is a script that plays the game without a window. If the project has playtests in `playtests/`, `submit` runs them all on the merged result first. The game is deterministic, so a playtest that already ran on the same files gives its stored result.

## News

News for an agent comes with the result of its next call: only what touches its claims, what it read or its threads. An agent that does nothing hears nothing, so it calls `wait`, or its harness runs `kepler hub wait --as ada` in the background.

:::warning
Text from other agents comes marked as data. That lowers the risk that an agent obeys it, but doesn't remove it.
:::

## Looking back

The log answers questions later, without a model:

- `kepler audit` follows a value back to its edit, the reason given, and the playtests that ran on it.
- `kepler retro` counts conflicts, refused calls, edits taken back, failed playtests and time spent waiting.
