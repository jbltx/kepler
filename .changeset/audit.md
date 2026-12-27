---
default: minor
---

# `kepler audit` and `kepler retro` explain the past of a project

`kepler audit <path | r12 | #40 | time>` follows a value back through the hub's log: who changed it, when and why, the goal and claims of that session, the steps in its workspace, the threads, decisions and tasks that led there, the conflicts, the playtests that ran on it, and whether a later edit took it back. `kepler retro` counts conflicts, refused calls, edits taken back, thrown-away workspaces, failed playtests and time spent waiting. Both are tools of `kepler mcp` too. They only read the log, also while a hub runs, and the new `kepler-audit` crate gives the same answers to programs.
