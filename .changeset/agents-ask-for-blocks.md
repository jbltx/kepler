---
default: minor
---

# An agent asks for a project's block, and its owner adds it

In a project, the MCP tool `block` with `do: ask` asks the owner for a block by its name, and says why. No file changes. `kepler block asked` lists the open requests, each with the `kepler block add` command to run. Once the project has the block, the hub sets the request done and tells the agent. `kepler block refuse <name>` refuses one, also without a running hub. A request holds only a plain block name, and each agent has at most 8 open ones.
