---
default: minor
---

# Agents use the hub as tools with `kepler mcp`

`kepler mcp --as <agent>` is an MCP server for Claude Code, Codex and other programs. It gives an agent twelve tools, such as `start`, `read`, `edit`, `claim`, `say` and `wait`. Each result also has the news for that agent, and its session ends with the program. The README of `apps/kepler` has the setup.
