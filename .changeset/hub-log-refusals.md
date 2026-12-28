---
default: minor
---

# The hub logs refused calls, and `kepler retro` counts them

Each call of a session that the hub turns down is now a small entry in the log: who, the kind of request, the code and the path, if there is one. That covers wrong arguments, a claim in the way, a path that the agent may not write, what the hub can't do yet, and a submit that a failed playtest turned down. A call without a session isn't logged.

`kepler retro` counts all of them, by request and why, such as `edit: notAllowed`. Its note that it can't is gone. Older logs still open, with only their conflicts and stopped submits.
