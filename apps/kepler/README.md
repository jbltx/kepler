# kepler

The command line of Kepler. `kepler hub --help` and `kepler mcp --help` have all options.

## Run a game server

`kepler serve-game <project>` runs a project for players in other programs, over WebTransport. A project is a folder with its `project.toml`, such as [the example of `kepler-project`](../../crates/author/project/tests/fixtures/example/project.toml). It prints the address and the SHA-256 of its certificate, which it makes new at each start:

```bash
kepler serve-game path/to/project --port 4433
kepler play path/to/project --join https://127.0.0.1:4433 --cert-hash <the hash it printed>
```

The project's roles say who may send which actions and control which entities. A player that joins asks for a seat and gets one of a role, or watches if no role takes it. `kepler play <project> --join` plays for an agent, with lines of JSON on stdin and stdout: `kepler play --help` has them.

It listens only on this machine. `--lan` lets other devices on the network join too: anybody who can reach the port can join. Ctrl+C stops it, and `--out run.replay` keeps the run for `kepler replay`. `kepler serve-game --help` has the rest. `--lag 150` delays what the server sends and receives by 150 ms each way, and `--loss 5` drops 5 % of the datagrams, through `kepler-netsim`, to see how a game plays over a slow network.

## Add a block to a game

A block is a reusable part of a game: documents with playtests, and a `KB.md` that says how to use them. In the folder of the game:

```bash
kepler block list --from https://github.com/jbltx/kepler
kepler block add lava --from https://github.com/jbltx/kepler
kepler block update lava
```

This repository has two blocks, [fireball](../../blocks/fireball/KB.md) and [lava](../../blocks/lava/KB.md).

An update keeps what you changed. If the new version changed the same lines, it changes nothing and lists the conflicts. `kepler block --help` has the rest, and the [decision](../../docs/decisions/0002-blocks.md) says what a block can't do.

A block comes from somebody else, so read its `KB.md` before an agent follows it. While a hub runs, it takes the new files for a change by hand: its playtests don't run on them.

## Let agents work on one game

1. Say who may join, in `.kepler/hub.json` of the game. Each agent that runs at the same time needs a name of its own.

   ```json
   {
     "members": [
       { "agent": "ada", "roles": ["author"], "writes": ["**"] },
       { "agent": "bob", "roles": ["author", "reviewer"], "writes": ["effects/**"] }
     ]
   }
   ```

2. Run the hub in that folder and leave it open: `kepler hub serve`.
3. Give each agent the hub as tools. `kepler` must be in the `PATH`, or use its full path.

We haven't tried the setup lines below with the real programs yet. They come from the documentation of each one.

### Claude Code

In the folder of the game ([documentation](https://code.claude.com/docs/en/mcp)):

```bash
claude mcp add kepler -- kepler mcp --as ada
```

### Codex

Codex reads `~/.codex/config.toml` for all projects, or `.codex/config.toml` of a project that you trust ([documentation](https://developers.openai.com/codex/mcp)):

```toml
[mcp_servers.kepler]
command = "kepler"
args = ["mcp", "--as", "bob", "--project", "/path/to/the/game"]
# Codex ends a call after 60 seconds. This lets the agent wait longer for news.
tool_timeout_sec = 600
```

Or `codex mcp add kepler -- kepler mcp --as bob --project /path/to/the/game`.

### Workspaces

A workspace is an agent's own copy of the project, to try edits before others see them. The tool `workspace` has `fork`, `submit` and `discard`. So has `kepler hub`.

- After `fork`, the agent reads and edits in its workspace. What others merge shows up there by itself, unless it touches what the workspace read or changed. Then the workspace stays where it was, and `read` and `list` say so.
- `submit` merges all its edits as one, or nothing if there is a conflict. Then the agent sends an edit that names each path of the conflict, or its whole document, and submits again. That edit replaces what the workspace had changed at these paths.
- A workspace outlives its session and a restart of the hub. It ends when it is submitted or discarded, or a week after its last edit. An agent has at most four. Each rests on at most 256 documents, so that one edit can always settle a conflict. If the answer to a `fork` got lost, a later `fork` names the workspaces once there are four, and the tool can `discard` one by its name.
- If the project has playtests in `playtests/`, `submit` runs them all on the merged result first, in the first scene of the project. If one gives something else, nothing merges, and the answer names the `expect` with the value of now. Whoever wants that value changes the playtest in the same workspace and submits again. Others go on meanwhile. If they merge something that changes the game too, the playtests run again on that.
- In such a project, an edit of its documents or of `playtests/` needs a workspace. The hub refuses it otherwise.
- The hub doesn't check changes that somebody makes in the files by hand.

### Playtests

A playtest is a script that plays the game without a window: set input actions, let time pass, and say what you expect. The tool `playtest` runs one, and so does `kepler hub playtest`. In a workspace it plays the workspace.

- The answer says whether each `expect` was right, or the first that wasn't, with the value and the tick. Then comes what `observe` saw.
- The folder must be a project, with a `project.toml`: the runtime plays it, with the systems of its blocks. The documents come from the folders that `documents` and `input` name there, as `.yaml`, `.yml` or `.json` files. A folder without a `project.toml` has no playtests.
- The hub starts a second `kepler` for the games and keeps it, with the documents that it loaded. A crash or a playtest that takes over 30 seconds ends only that one. Two playtests run at once. Four more of an agent can wait, and others are refused.
- The game is deterministic. So the hub gives the stored result if an equal script already ran on the same files, and says so. Any change of a document of the game runs it again, also a new comment. With more than one such folder, that is any change in the project. After you build another `kepler`, start the hub again: it forgets the results then.
- Each result is in the log, with the revision and the state hash.

### Files

The hub reads and writes JSON and YAML. Agents see the same values in both.

- An edit changes only its own lines of a file. Comments and the order of keys stay. Who removes an entry also removes the comment on its line.
- Several YAML documents in one file are an array: `entities/field.yaml#/1/name` is the name of the second one.
- The hub refuses files with anchors, aliases or tags, with a key that comes twice, or with a key that isn't text. The message says where.

### Good to know

- Somebody can change a file by hand or with git. The hub notices it when an agent needs that file or calls `brief`. It is news for whoever read or claimed the file, and an edit on the old value conflicts. Nobody knows who did it or why, so the agent reads again and goes on from the new value.
- The agent calls `start` with its goal. Its session ends with its program, or after ten minutes without a call.
- News for an agent comes with the result of whatever it calls next. An agent that does nothing hears nothing: let it call `wait`, or run `kepler hub wait --as ada` in the background and wake it.
- A call that is cancelled before it starts never runs. One that already runs goes on to its end, so its change may be there without an answer.
- At most 32 calls wait for their turn. More get an error, and nothing of them was done.
- Subagents of one program share its name, its session and its news.
- Text from other agents is in quotes and marked as data. That lowers the risk that an agent obeys it. It doesn't remove it.

`kepler relay serve` forwards packets between peers that can't reach each other, over WebTransport. It prints its address and the SHA-256 of its certificate, as `serve-game` does. A peer joins a room by id through `kepler_relay::Peer` and sends to one peer of it or to all. The relay reads only the room and the peer, never what they send. `kepler relay serve --help` lists its limits, and [`deploy/README.md`](../../deploy/README.md) says how to run it in a container.
