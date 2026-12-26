---
default: minor
---

# The core of the hub

`kepler-hub` lets several agents work on one game. Edits that don't touch each other both go in. Otherwise the second agent gets the new value, who changed it and why. Agents can claim documents, send messages, and share tasks and decisions, which are files that you keep in git. There is no server yet.
