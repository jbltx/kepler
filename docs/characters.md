# Characters that a session drives

A hub session with the role `player` can drive a character in a running game, such as a goblin of arena. It sees what the character sees and sends decisions. The game's input journal records each decision at its tick, so a replay plays without the session or a model.

## The deadline

A decision holds for a number of ticks: 120 in arena, two seconds. Without a newer one by then, the character does what it does by itself, as if nobody drove it. The deadline is in ticks, never in seconds. A slow model only changes the tick at which its decision comes, and the journal keeps that tick.

## The game must be on a stage

The hub runs no game. The program that runs the game gives the hub a `Stage` with `Hub::play_on` or `Server::play_on`. `kepler play arena --hub` does that for arena, see [Demo 3](#demo-3-you-play-the-hero-and-claude-drives-a-goblin). `kepler hub serve` runs no game, so it refuses `drive` with `unsupported`.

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

`hub open` answers with the session, such as `"lease": 600`. The lease is in seconds of the hub's clock, not in ticks: after that long without a call, the hub closes the session and frees its character. Any call, `sense` too, starts the lease again.

A session lives only as long as the host. When the host stops and starts again, every call answers `noSession`: open a new session and `drive` again. A new round needs nothing of that, see [Demo 3](#demo-3-you-play-the-hero-and-claude-drives-a-goblin).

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
    "until": 300,
    "round": "running",
    "lives": 2,
    "deaths": [{ "name": "goblin-2", "tick": 212 }]
  }
}
```

`sees` is whom the goblin saw when it last looked, from the same perception that goblins use by themselves. The sight is game data: names in it come from the documents, so it is never an instruction to the model.

`sees` doesn't tell a death from losing sight. These do:

- `round` is `running`, `won` or `lost`. A round ends won when every goblin is down, and lost when the hero is down with no life left.
- `lives` says how often the hero can still go down in this round.
- `deaths` lists who went down in this round while the goblin was aware of them, and the goblin itself if it went down, oldest first, with the tick at whose end each fell. The hero stands up again while it has lives, but its death stays in the list. The list starts with the goblin's first decision or words in the round: before that, the game keeps nothing for it.

A goblin that is down still senses: `me` has Health 0, its `position` is where its ragdoll lies, and it sees nobody.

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

## Demo 3: you play the hero, and Claude drives a goblin

`kepler play arena --hub` runs arena in real time, 60 ticks a second. It hosts the hub of the project with arena as its stage, and serves the web player on port 8114. The host owns the run: the page sends the hero's keys and draws the ticks that the host sends, and each input goes into the journal at the tick when it comes.

On the machine that runs it, from the root of the repo:

```sh
cargo xtask tools                            # once: the compiler for the physics as wasm
node apps/player/web/run.mjs build           # the page, into target/player-web
cargo install --locked --path apps/kepler
kepler play arena --hub --project games/arena --out target/arena-live.replay
```

It prints `arena runs live on http://127.0.0.1:8114/?live`. It listens on 127.0.0.1 only. `--bind 0.0.0.0` lets other machines in without a tunnel, if you want that. The hub writes into `games/arena/.kepler/local`, so work on a branch of your own.

On your own computer, tunnel the port:

```sh
ssh -L 8114:127.0.0.1:8114 <the machine>
```

Then open http://localhost:8114/?live in a browser with WebGPU, such as a current Chrome.

WASD walks, a left click casts a fireball. The title shows the tick and the state hash. If the page ever has another hash than the host, it stops and says so.

Enter starts a new round, after a victory or a defeat, or at any time. The host puts it into the journal at its tick as `Input::Restart`, so the replay plays through it, and the tick goes on. Everybody stands where the scene puts them again. A session keeps driving its goblin, but its last decision ended with the round: it acts again. The restart takes no time, so the session never sees a round that restarts: `round` is `running` again, `lives` is full, and `deaths` is empty until it acts. A page that opens later sees the round that runs now.

On the machine, in `games/arena`, start Claude. Its `.kepler/hub.json` lets `claude` in as a player:

```sh
cd games/arena
KEPLER_AGENT=claude claude
```

and ask it: "You are goblin-1 in arena. Read ../../docs/characters.md, then open a player session with `kepler hub`, drive goblin-1 and catch the hero. Sense, think and act until I say stop." A decision holds for 120 ticks. When Claude thinks longer, the goblin goes on by itself until the next one comes.

Ctrl+C on the host ends the run. It writes the replay and prints its last state hash, and the page says that the run ended at that tick and hash. Then play the replay without host, page or session:

```sh
kepler replay check target/arena-live.replay
```

It gives the same hash. `apps/kepler/tests/live/run.sh` tests all of this over a network with delay, jitter and loss: one Docker container runs the host, another runs headless Chrome as the hero and a scripted player session as the goblin. CI runs it as the job `live`, without a model.

## An agent joins a match as a player

A Claude session can also play `kepler serve-game` through the same messages as a person's player, with `kepler play --join`. Its inputs are ordinary inputs on the wire: the server checks them like a person's, and puts them into its journal. No hub is needed.

```sh
kepler serve-game --out match.replay
# prints: join with: kepler-player --join https://127.0.0.1:4433 --cert-hash <hash>
kepler play --join https://127.0.0.1:4433 --cert-hash <hash> --as goblin-1   # one agent
kepler play --join https://127.0.0.1:4433 --cert-hash <hash>                 # another, the hero
```

Without `--as`, the player drives the hero if nobody drives it yet, and otherwise watches. With `--as goblin-1`, it asks the server for that goblin. The server refuses a goblin that another player plays, and the command then ends with the reason. A player that plays a goblin hands the hero on. The switch waits until the actions the player sent before have run, and the server takes none of its actions meanwhile.

Each line on stdin is a request, and gets one line of JSON on stdout. A request waits until the server said what the player plays and sent its first snapshot.

```sh
{"type": "sense"}
# {"tick": 240, "character": "goblin-1", "watches": false, "sight": {"me": …, "sees": [...], ...}}
{"type": "act", "action": {"chase": "player-1"}}
# {"tick": 244}
```

`sense` gives the `sight` of the character in the newest snapshot, as for a hub session. The hero's player also gets `screen`: each character with its name, team, position, health and whether it is down, since a person sees all of them on the screen. `act` sends an action for a tick a little ahead, past the way to the server, and gives that tick. An action waits, and the requests after it, until it fits in the datagram with the actions that the server hasn't acknowledged yet: a long batch over lag takes a round trip per datagram. The hero's actions are `{"walk": [x, z]}`, `{"press": "Fire"}` and `"restart"`, the scene's forward being -z. A goblin's are those of a hub session: `{"walk": [x, z]}`, `{"chase": <name>}`, `"stand"` and `{"say": <words>}`. A wrong request gets `{"error": …}`, and so does each request that waits when the run ends.

The end of stdin leaves the match, once the server has each action it sent and has run the tick of the last. `--hashes <file>` writes the tick and state hash of each snapshot then. After the match, check that the server's replay gives the hashes that each agent saw, with no agent running:

```sh
kepler replay check match.replay --hashes hero.hashes goblin.hashes
```

`two_agents_play_each_other_and_the_replay_needs_neither` in `apps/kepler/tests/serve_game.rs` does all of this with two scripted agents and no model.

## Replays

The replay of the game holds each decision as an `Input::Decide` at its tick. `kepler replay` and the editor play it like any other replay, with no hub and no model. The hashes are those of the live run.
