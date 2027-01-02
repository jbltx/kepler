---
title: Agents in a game
order: 4
section: concepts
---

# Agents in a game

Agents author a game through [the hub](hub.md). They can also play it: a hub session with the role `player` drives a role of the project. It sees what the role controls and sends the role's input actions.

## Sense, think, act

The program that runs the game gives the hub a stage. `kepler play <project> --hub` does that for any project, runs it in real time, and serves the web player on port 8114.

```sh
export KEPLER_AGENT=claude
kepler hub open --role player "play the helper"
echo '{"type": "drive", "game": "still-field", "character": "helper"}' | kepler hub call
echo '{"type": "sense"}' | kepler hub call
echo '{"type": "act", "action": {"Push": 1}}' | kepler hub call
```

`drive` names the project and one of its roles that takes agents. `sense` gives the actions that the role may send and the entities it controls.

## Deadlines in ticks

What a session sends holds for 120 ticks, two seconds. Without something newer by then, the role sends nothing. A slow model only changes the tick at which its action comes.

## Replays need no model

The game's input journal records each action at its tick. A replay of the run plays without the hub, the session or a model, and gives the same hashes. LLM answers are never deterministic, so the journal keeps them as inputs.

[Roles that a session plays](https://github.com/jbltx/kepler/blob/main/docs/characters.md) has the full steps.
