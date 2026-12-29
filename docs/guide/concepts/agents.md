---
title: Agents in a game
order: 4
section: concepts
---

# Agents in a game

Agents author a game through [the hub](hub.md). They can also play it: a hub session with the role `player` drives a character, such as a goblin of arena. It sees what the character sees and sends decisions.

## Sense, think, act

The program that runs the game gives the hub a stage. `kepler play arena --hub` does that for arena, runs it in real time, and serves the web player on port 8114 for a person who plays the hero.

```sh
export KEPLER_AGENT=claude
kepler hub open --role player "play goblin-1 and catch the hero"
echo '{"type": "drive", "game": "arena", "character": "goblin-1"}' | kepler hub call
echo '{"type": "sense"}' | kepler hub call
echo '{"type": "act", "action": {"chase": "player-1"}}' | kepler hub call
```

`sense` gives whom the character sees, from the same perception that goblins use by themselves. In arena a goblin can `walk`, `chase` someone it sees, `stand`, or `say` a line.

## Deadlines in ticks

A decision holds for a number of ticks: 120 in arena, two seconds. Without a newer one by then, the character does what it does by itself. A slow model only changes the tick at which its decision comes.

## Replays need no model

The game's input journal records each decision at its tick. A replay of the run plays without the hub, the session or a model, and gives the same hashes. LLM answers are never deterministic, so the journal keeps them as inputs.

[Characters that a session drives](https://github.com/jbltx/kepler/blob/main/docs/characters.md) has the full steps, with a demo where you play the hero and Claude drives a goblin.
