---
default: major
---

# `kepler play <project> --hub` runs any project live

It runs the project in real time, hosts its hub and serves the web player. People on the page and
player sessions take seats of the project's roles and send the actions of their role, as with
`kepler serve-game`. `kepler replay check <replay> --project <project>` checks its replay.

- A session drives a role: `{"type": "drive", "game": <the project's name>, "character": <role>}`. An
  action is `{"<action>": <number>}` and holds for 120 ticks.
- A seat that somebody takes or gives back is an input of its tick, in the steps for the pages and in
  the replay. So a role's actions run the abilities of what the role `controls`.
- The page asks for a seat with `take person`, and sends the runtime's `Actions` when they change.
- The command runs no built-in game any more, and has no `--project`: name the folder.
- `kepler replay` reads no replay of the built-in game any more.
