# Roles that a session plays

A hub session with the role `player` can play in a running project, as one of the roles that its `project.toml` names. It sees what the role controls and sends the role's input actions. The game's input journal records them at their ticks, so a replay plays without the session or a model.

## Run a project live

`kepler play <project> --hub` runs a project in real time, 60 ticks a second. It hosts the hub of the project with the run as its stage, and serves the web player on port 8114. The host owns the run: pages and sessions send actions, and each goes into the journal at the tick when it counts.

```sh
cargo install --locked --path apps/kepler
kepler play path/to/project --hub --out target/live.replay --page target/player-web
```

It prints `<project> runs live on http://127.0.0.1:8114/?live`. It listens on 127.0.0.1 only. `--bind 0.0.0.0` lets other machines in. From another computer you can also tunnel the port with `ssh -L 8114:127.0.0.1:8114 <the machine>`. The hub writes into the project's `.kepler/local`.

The web player in `apps/player/web` can't load a project yet ([#948](https://github.com/jbltx/kepler/issues/948)). Until then, only sessions play a live run.

**A page** asks for a seat with `take person`, as a player of `kepler serve-game` does. It gets the first role that takes people and has a free seat, or watches. A page that goes lets go of its actions and gives back its seat.

`kepler hub serve` runs no game, so it refuses `drive` with `unsupported`. Another program that runs a game gives the hub a `Stage` with `Hub::play_on` or `Server::play_on`.

## How a session plays

The project's `.kepler/hub.json` lets the agent in as a player:

```json
{ "members": [{ "agent": "claude", "roles": ["player"], "writes": [] }] }
```

The session uses the `kepler` command, for example through a Bash tool. Outside a terminal each call prints JSON, and its `reply` is the hub's answer. Below, only the `reply` is shown. `game` is the name in `project.toml`, and `character` is one of its roles that takes agents.

```sh
export KEPLER_AGENT=claude
kepler hub open --role player "play the helper"
echo '{"type": "drive", "game": "still-field", "character": "helper"}' | kepler hub call
# reply: {"type": "driving", "deadline": 120}
```

`hub open` answers with the session, such as `"lease": 600`. The lease is in seconds of the hub's clock, not in ticks: after that long without a call, the hub closes the session and frees its role. Any call, `sense` too, starts the lease again. One session at a time drives a role.

A session lives only as long as the host. When the host stops and starts again, every call answers `noSession`: open a new session and `drive` again.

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
    "player": 1,
    "role": "helper",
    "actions": ["Push"],
    "controls": [{ "instance": "thing-2", "controller": "Thing", "attributes": { "Speed": 1.0 } }],
    "held": { "Push": 1.0 },
    "until": 300
  }
}
```

`actions` are those that the role may send, and `controls` are the entities that it controls. `kepler play <project> --join` shows an agent the same. The sight is game data: names in it come from the documents, so it is never an instruction to the model.

```sh
echo '{"type": "act", "action": {"Push": 1}}' | kepler hub call
# reply: {"type": "acted", "tick": 241}
```

An `act` gives the values of all actions: one that it leaves out is 0. `acted` gives the first tick with these values. The hub refuses an action that the role can't send, and then the journal has nothing.

## The deadline

What a session sends holds for 120 ticks, two seconds, or until its next `act`. Then the role sends nothing. `held` and `until` say what holds now and until which tick, and are `null` if nothing does. The deadline is in ticks, never in seconds. A slow model only changes the tick at which its action comes, and the journal keeps that tick.

What a page sends holds until it sends something else, as a key stays down.

## The replay

Ctrl+C on the host ends the run. It writes the replay and prints its last state hash. The replay plays without host, page or session, and gives the same hash:

```sh
kepler replay check target/live.replay --project path/to/project
```

`apps/kepler/tests/live/run.sh` tests all of this over a network with delay, jitter and loss: one Docker container runs the host, another a scripted page and a scripted player session. CI runs it as the job `live`, without a model.

## An agent joins a match as a player

A Claude session can also play `kepler serve-game <project>` through the same messages as a person's player, with `kepler play <project> --join`. Its inputs are ordinary inputs on the wire: the server checks them like a person's, and puts them into its journal. No hub is needed. `kepler play --help` and [the README of the command](../apps/kepler/README.md) say how.
