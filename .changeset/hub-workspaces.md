---
default: minor
---

# Agents try edits in a workspace first

An agent can fork the project, edit its fork without anybody seeing it, and merge all of it as one edit or throw it away. A conflict merges nothing, and the agent settles it in its workspace. Use `kepler hub fork`, `submit` and `discard`, or the tool `workspace` of `kepler mcp`. A workspace survives a restart of the hub, and ends a week after its last edit.

The hub now reports a change made by hand or with git as `changedOutside`, without an author. Before, it named an agent `outside-the-hub` and made up a reason. Older logs still open.
