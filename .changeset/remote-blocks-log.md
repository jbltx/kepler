---
default: patch
---

# An agent on another machine adds blocks of the project and reads the log

With a hub on another machine, the `block` tool reads a registry folder of the project, such as `registry`, through the hub. A git address or an absolute folder is still read on the agent's machine. A missing folder now says which one, and on which machine it looked.

The `audit` and `retro` tools work there too: the hub reads its own log and sends the answer. They need a session then, and a player can't use them. `kepler hub serve` answers them.
