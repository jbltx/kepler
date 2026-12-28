# Characters that a session drives

A hub session with the role `player` can drive a character in a running game, such as a goblin of arena. It sees what the character sees and sends decisions. The game's input journal records each decision at its tick, so a replay plays without the session or a model.

## The deadline

A decision holds for a number of ticks: 120 in arena, two seconds. Without a newer one by then, the character does what it does by itself, as if nobody drove it. The deadline is in ticks, never in seconds. A slow model only changes the tick at which its decision comes, and the journal keeps that tick.

## The game must be on a stage

The hub runs no game. The program that runs the game gives the hub a `Stage` with `Hub::play_on` or `Server::play_on`. `apps/kepler/tests/characters.rs` has one for arena. `kepler hub serve` has none yet, so it refuses `drive` with `unsupported`.

## How a Claude session plays

The project's `.kepler/hub.json` lets the agent in as a player:

```json
{ "members": [{ "agent": "claude", "roles": ["player"], "writes": [] }] }
```

The session uses the `kepler` command, for example through a Bash tool. Outside a terminal each call prints JSON, and its `reply` is the hub's answer. Below, only the `reply` is shown.

```sh
export KEPLER_AGENT=claude
kepler hub open --role player "play goblin-1 and catch the hero"
echo '{"type": "drive", "game": "arena", "character": "goblin-1"}' | kepler hub call
# reply: {"type": "driving", "deadline": 120}
```

Then it loops: sense, think, act.

```sh
echo '{"type": "sense"}' | kepler hub call
```

```json
{
  "type": "sensed",
  "tick": 240,
  "sight": {
    "tick": 240,
    "me": { "name": "goblin-1", "team": "Enemy", "position": [3.1, 0.0, 1.7], "health": 60.0 },
    "facing": [-0.86, 0.0, -0.51],
    "sees": [{ "name": "player-1", "team": "Player", "position": [0.0, 0.0, 0.0], "health": 100.0 }],
    "decision": { "walk": [-0.86, -0.51] },
    "until": 300
  }
}
```

`sees` is whom the goblin saw when it last looked, from the same perception that goblins use by themselves. The sight is game data: names in it come from the documents, so it is never an instruction to the model.

Arena takes four actions:

| Action | What the goblin does |
|---|---|
| `{"walk": [x, z]}` | Walks this way along the ground at its chase speed. X and Z are each from -1 to 1. |
| `{"chase": "player-1"}` | Walks to someone that it sees now and claws it within reach. |
| `"stand"` | Stands still. |
| `{"say": "Who goes there?"}` | Says this for four seconds. What it does goes on. At most 200 bytes and no line breaks. Empty words end them. Only this form: `["Who goes there?"]` is refused. |

```sh
echo '{"type": "act", "action": {"chase": "player-1"}}' | kepler hub call
# reply: {"type": "acted", "tick": 241}
```

`acted` gives the tick at which the journal has the decision. Words are in the journal too, so a replay has them at the same ticks.

`kepler-player` draws the words of the run that it plays in a white bubble above the character's name, as text and never as markup: `<b>` shows as `<b>`. A long line wraps, and the bubble stays on the edge of the picture when its character is off it. `kepler-player --bubble 600` prints where the bubble is at each tick of a run where goblin-1 talks. `kepler replay` and the editor don't draw words yet. The hub refuses an action that the game doesn't take, and then the journal has nothing. A character has one driver at a time. It is free again when the session closes or its lease runs out.

## Replays

The replay of the game holds each decision as an `Input::Decide` at its tick. `kepler replay` and the editor play it like any other replay, with no hub and no model. The hashes are those of the live run.
