# kepler

The command line of Kepler. `kepler hub --help` and `kepler mcp --help` have all options.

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
- Nothing plays the game before a merge yet.

### Good to know

- Somebody can change a file by hand or with git. The hub notices it when an agent needs that file or calls `brief`. It is news for whoever read or claimed the file, and an edit on the old value conflicts. Nobody knows who did it or why, so the agent reads again and goes on from the new value.
- The agent calls `start` with its goal. Its session ends with its program, or after ten minutes without a call.
- News for an agent comes with the result of whatever it calls next. An agent that does nothing hears nothing: let it call `wait`, or run `kepler hub wait --as ada` in the background and wake it.
- A call that is cancelled before it starts never runs. One that already runs goes on to its end, so its change may be there without an answer.
- At most 32 calls wait for their turn. More get an error, and nothing of them was done.
- Subagents of one program share its name, its session and its news.
- Text from other agents is in quotes and marked as data. That lowers the risk that an agent obeys it. It doesn't remove it.
